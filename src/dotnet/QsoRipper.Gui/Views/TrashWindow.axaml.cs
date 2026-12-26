using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using QsoRipper.Gui.ViewModels;

namespace QsoRipper.Gui.Views;

internal sealed partial class TrashWindow : Window
{
    public TrashWindow()
    {
        InitializeComponent();
        AddHandler(KeyDownEvent, HandleShortcut, RoutingStrategies.Tunnel);
    }

    protected override async void OnOpened(EventArgs e)
    {
        base.OnOpened(e);
        if (DataContext is TrashViewModel vm && !vm.IsRestoring)
        {
            await vm.RefreshAsync();
            if (IsVisible)
            {
                this.FindControl<DataGrid>("TrashGrid")?.Focus();
            }
        }
    }

    private void CloseTrash(object? sender, RoutedEventArgs e) => Close();

    private void HandleShortcut(object? sender, KeyEventArgs e)
    {
        if (DataContext is not TrashViewModel vm || e.KeyModifiers != KeyModifiers.None)
        {
            return;
        }

        switch (e.Key)
        {
            case Key.Escape:
                e.Handled = true;
                Close();
                break;
            case Key.F5:
                e.Handled = true;
                if (vm.RefreshCommand.CanExecute(null))
                {
                    vm.RefreshCommand.Execute(null);
                }
                break;
            case Key.R:
                e.Handled = true;
                if (vm.RestoreCommand.CanExecute(null))
                {
                    vm.RestoreCommand.Execute(null);
                }
                break;
        }
    }
}
