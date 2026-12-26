using QsoRipper.Domain;

namespace QsoRipper.Engine.RigControl;

/// <summary>
/// Maps a frequency in Hz to the corresponding amateur radio band.
/// </summary>
/// <remarks>
/// Ranges match the Rust <c>band_mapping::frequency_hz_to_band</c> implementation
/// and cover IARU band-plan allocations from 2200 m through 23 cm.
/// </remarks>
public static class BandMapping
{
    /// <summary>
    /// Map a frequency in Hz to the corresponding <see cref="Band"/> enum value.
    /// Returns <see cref="Band.Unspecified"/> when the frequency falls outside
    /// any recognized amateur band.
    /// </summary>
    public static Band FrequencyHzToBand(ulong hz) => Shared.Validation.BandRanges.FrequencyHzToBand(hz);
}
