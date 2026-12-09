using Avalonia.Controls;

namespace QsoRipper.Gui.Views;

internal sealed partial class UploadReconciliationView : UserControl
{
    public UploadReconciliationView() => InitializeComponent();

    internal void FocusList() => this.FindControl<ListBox>("UploadList")?.Focus();
}
