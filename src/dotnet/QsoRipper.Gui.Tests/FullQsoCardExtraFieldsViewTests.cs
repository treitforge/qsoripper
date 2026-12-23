using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Input.Raw;
using Avalonia.Threading;
using Avalonia.VisualTree;
using QsoRipper.Domain;
using QsoRipper.Gui.ViewModels;
using QsoRipper.Gui.Views;

namespace QsoRipper.Gui.Tests;

public sealed class FullQsoCardExtraFieldsViewTests
{
    [Fact]
    public void ImportedGridMarkerIsVisibleAndClearsWhenGridChanges()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }

            var source = new QsoRecord { WorkedCallsign = "W1AW/8", WorkedGrid = "FN31", WorkedGridUnverified = true };
            var card = FullQsoCardViewModel.ForEdit(new MinimalEngineClient(), source);
            var view = new FullQsoCardView { DataContext = card };
            var window = new Window { Width = 1200, Height = 900, Content = view };
            window.Show();
            window.Activate();
            Dispatcher.UIThread.RunJobs();
            view.FindControl<TabControl>("CardTabs")!.SelectedIndex = 1;
            Dispatcher.UIThread.RunJobs();
            try
            {
                var marker = view.GetVisualDescendants().OfType<TextBlock>()
                    .Single(text => text.Text == "Imported grid: unverified");
                Assert.True(marker.IsVisible);
                Assert.True(marker.Bounds.Width > 0 && marker.Bounds.Height > 0);
                card.WorkedGrid = "EN80";
                Dispatcher.UIThread.RunJobs();
                Assert.False(marker.IsVisible);
            }
            finally
            {
                window.Close();
                card.Dispose();
            }
        });
    }

    [Fact]
    public void StructuredFieldsCanBeAddedEditedAndRemovedWithKeyboard()
    {
        Dispatcher.UIThread.Invoke(() =>
        {
            if (Application.Current is null)
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
            }

            var card = FullQsoCardViewModel.ForEdit(new MinimalEngineClient(), new QsoRecord());
            var view = new FullQsoCardView { DataContext = card };
            var window = new Window { Width = 1200, Height = 900, Content = view };
            window.Show();
            window.Activate();
            Dispatcher.UIThread.RunJobs();
            view.FindControl<TabControl>("CardTabs")!.SelectedIndex = 6;
            Dispatcher.UIThread.RunJobs();
            try
            {
                var add = view.FindControl<Button>("ExtraFieldsBox")!;
                add.Focus();
                window.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                Dispatcher.UIThread.RunJobs();
                Assert.Single(card.ExtraFields);

                var key = view.GetVisualDescendants().OfType<TextBox>().Single(box => box.PlaceholderText == "Key");
                key.Focus();
                window.KeyTextInput("APP_TEST");
                var value = view.GetVisualDescendants().OfType<TextBox>().Single(box => box.PlaceholderText == "Value");
                value.Focus();
                window.KeyTextInput("first");
                window.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                window.KeyTextInput("second=value");
                Assert.Equal("APP_TEST", card.ExtraFields[0].Key);
                Assert.Equal($"first{Environment.NewLine}second=value", card.ExtraFields[0].Value);

                var remove = view.GetVisualDescendants().OfType<Button>().Single(button => Equals(button.Content, "Remove"));
                remove.Focus();
                window.KeyPressQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                window.KeyReleaseQwerty(PhysicalKey.Enter, RawInputModifiers.None);
                Assert.Empty(card.ExtraFields);
            }
            finally
            {
                window.Close();
                card.Dispose();
            }
        });
    }
}
