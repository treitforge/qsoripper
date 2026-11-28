using QsoRipper.Gui.Inspection;
using QsoRipper.Gui.ViewModels;

namespace QsoRipper.Gui.Tests;

public class SetupWizardValidationTests
{
    [Theory]
    [InlineData("FN31")]
    [InlineData("cn87ab")]
    [InlineData("FN31PR12")]
    [InlineData("FN31PR12AB")]
    public async Task StationStepAcceptsValidGrid(string grid)
    {
        var engine = new UxFixtureEngineClient(new UxCaptureFixture());
        using var owner = new MainWindowViewModel(engine);
        var wizard = new SetupWizardViewModel(engine, owner) { CurrentStepIndex = 1 };
        var station = Assert.IsType<StationProfileStepViewModel>(wizard.CurrentStep);
        station.ProfileName = "Home";
        station.Callsign = "N0CALL";
        station.OperatorCallsign = "N0CALL";
        station.GridSquare = grid;

        await wizard.NextCommand.ExecuteAsync(null);

        Assert.Equal(2, wizard.CurrentStepIndex);
    }

    [Theory]
    [InlineData("N31")]
    [InlineData("ZZ99")]
    [InlineData("FN31Z9")]
    public async Task StationStepRejectsMalformedGrid(string grid)
    {
        var engine = new UxFixtureEngineClient(new UxCaptureFixture());
        using var owner = new MainWindowViewModel(engine);
        var wizard = new SetupWizardViewModel(engine, owner) { CurrentStepIndex = 1 };
        var station = Assert.IsType<StationProfileStepViewModel>(wizard.CurrentStep);
        station.ProfileName = "Home";
        station.Callsign = "N0CALL";
        station.OperatorCallsign = "N0CALL";
        station.GridSquare = grid;

        await wizard.NextCommand.ExecuteAsync(null);

        Assert.Equal(1, wizard.CurrentStepIndex);
        Assert.Contains("grid", station.ValidationSummary!, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task SaveRechecksStationGridAfterReturningToCompletedStep()
    {
        var engine = new UxFixtureEngineClient(new UxCaptureFixture());
        using var owner = new MainWindowViewModel(engine);
        var wizard = new SetupWizardViewModel(engine, owner) { CurrentStepIndex = 5 };
        var station = Assert.IsType<StationProfileStepViewModel>(wizard.Steps[1]);
        station.GridSquare = "N31";

        await wizard.NextCommand.ExecuteAsync(null);

        Assert.Equal(1, wizard.CurrentStepIndex);
        Assert.Null(engine.LastSaveSetupRequest);
    }
}
