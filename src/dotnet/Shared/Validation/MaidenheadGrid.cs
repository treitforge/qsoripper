namespace QsoRipper.Shared.Validation;

internal static class MaidenheadGrid
{
    public static bool IsValid(string? value)
    {
        var grid = value?.Trim().ToUpperInvariant();
        if (grid is null || grid.Length < 4 || grid.Length > 10 || grid.Length % 2 != 0)
        {
            return false;
        }

        for (var index = 0; index < grid.Length; index++)
        {
            var character = grid[index];
            var pair = index / 2;
            var valid = pair switch
            {
                0 => character is >= 'A' and <= 'R',
                1 or 3 => character is >= '0' and <= '9',
                _ => character is >= 'A' and <= 'X',
            };
            if (!valid)
            {
                return false;
            }
        }

        return true;
    }
}
