using QsoRipper.Shared.Formatting;

namespace QsoRipper.Gui.Tests;

public sealed class FrequencyFormatterTailTests
{
    [Theory]
    [InlineData("14.225.1", 14_225_100ul)]
    [InlineData("14.225.12", 14_225_120ul)]
    [InlineData("14.225.123", 14_225_123ul)]
    [InlineData("14.225.01", 14_225_010ul)]
    [InlineData("14.225.001", 14_225_001ul)]
    public void RadioStyleFrequencyTailUsesItsDisplayedPrecision(string input, ulong expected)
    {
        Assert.True(FrequencyFormatter.TryParseMhzToHz(input, out var actual));
        Assert.Equal(expected, actual);
    }
}
