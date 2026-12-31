using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage;

/// <summary>A durable record of a potentially sent provider upload.</summary>
public sealed record UploadClaim(string LocalId, CreateSyncProvider Provider, string Revision,
    QsoRecord AttemptedQso, Timestamp AttemptedAt, string? CreateOperationId);

/// <summary>An operator decision about an uncertain upload.</summary>
public enum UploadClaimResolution
{
    None = 0,
    AlreadyUploaded = 1,
    VerifiedNotUploadedAllowRetry = 2,
}

/// <summary>Computes the portable stripe for a provider upload guard.</summary>
public static class UploadGuardStripe
{
    /// <summary>Returns the same stripe for all engines that share a logbook.</summary>
    public static byte Get(string identity, CreateSyncProvider provider, string localId)
    {
        ArgumentNullException.ThrowIfNull(identity);
        ArgumentNullException.ThrowIfNull(localId);
        var providerNumber = provider switch
        {
            CreateSyncProvider.Qrz => (byte)1,
            CreateSyncProvider.Lotw => (byte)2,
            _ => throw new ArgumentOutOfRangeException(nameof(provider)),
        };
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        hash.AppendData("qsoripper-upload-lock-v1\0"u8);
        Append(hash, identity);
        hash.AppendData([providerNumber]);
        Append(hash, localId);
        return (byte)(hash.GetHashAndReset()[0] & 63);
    }

    private static void Append(IncrementalHash hash, string value)
    {
        var bytes = Encoding.UTF8.GetBytes(value);
        Span<byte> length = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(length, checked((uint)bytes.Length));
        hash.AppendData(length);
        hash.AppendData(bytes);
    }
}

/// <summary>Applies provider metadata without discarding later operator edits.</summary>
public static class UploadClaimMetadata
{
    private static readonly string[] LegacyQrzLogidFields = ["APP_QRZLOG_LOGID", "APP_QRZ_LOGID"];

    /// <summary>Checks the allowed characters in a QRZ log ID.</summary>
    public static bool IsValidQrzLogid(string? value) =>
        !string.IsNullOrEmpty(value) && value.Length <= 256 &&
        value.All(static character => char.IsAsciiLetterOrDigit(character) || character is '-' or '_' or '.');

    /// <summary>Checks for a dedicated or legacy QRZ log ID.</summary>
    public static bool HasAnyQrzLogid(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);
        if (!string.IsNullOrWhiteSpace(qso.QrzLogid))
        {
            return true;
        }
        return LegacyQrzLogidFields.Any(key =>
            qso.ExtraFields.TryGetValue(key, out var value) && !string.IsNullOrWhiteSpace(value));
    }

    /// <summary>Normalizes numeric QRZ IDs without limiting their length.</summary>
    public static string NormalizeQrzLogid(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        if (value.Length == 0 || value.Any(static character => character is < '0' or > '9'))
        {
            return value;
        }
        var offset = 0;
        while (offset < value.Length - 1 && value[offset] == '0')
        {
            offset++;
        }
        return offset == 0 ? value : value[offset..];
    }

    /// <summary>Checks the QRZ IDs that either engine's startup repair could use.</summary>
    public static bool HasQrzLogid(QsoRecord qso, string qrzLogid)
    {
        ArgumentNullException.ThrowIfNull(qso);
        ArgumentNullException.ThrowIfNull(qrzLogid);
        if (!string.IsNullOrWhiteSpace(qso.QrzLogid))
        {
            return string.Equals(NormalizeQrzLogid(qso.QrzLogid), NormalizeQrzLogid(qrzLogid), StringComparison.Ordinal);
        }
        foreach (var key in LegacyQrzLogidFields)
        {
            if (qso.ExtraFields.TryGetValue(key, out var value) &&
                (string.Equals(NormalizeQrzLogid(value), NormalizeQrzLogid(qrzLogid), StringComparison.Ordinal) ||
                 string.Equals(NormalizeQrzLogid(value.Trim()), NormalizeQrzLogid(qrzLogid), StringComparison.Ordinal)))
            {
                return true;
            }
        }
        return false;
    }

    /// <summary>An absent sent flag permits sync. An explicit negative flag prevents it.</summary>
    public static bool IsLotwExcluded(QsoRecord qso)
    {
        ArgumentNullException.ThrowIfNull(qso);
        return (qso.HasLotwSent && !qso.LotwSent) ||
            qso.LotwSentStatus is not (QslStatus.Unspecified or QslStatus.Yes or QslStatus.Queued or QslStatus.Requested);
    }

    /// <summary>Checks current provider state while the upload guard is held.</summary>
    public static bool IsEligible(QsoRecord qso, CreateSyncProvider provider)
    {
        ArgumentNullException.ThrowIfNull(qso);
        if (qso.DeletedAt is not null)
        {
            return false;
        }
        if (provider == CreateSyncProvider.Qrz && qso.HasQrzLogid && qso.QrzLogid.Length > 0 &&
            !IsValidQrzLogid(qso.QrzLogid))
        {
            throw new InvalidOperationException("The QRZ log ID is invalid. Review the QSO before uploading.");
        }
        return provider switch
        {
            CreateSyncProvider.Qrz => qso.SyncStatus is SyncStatus.LocalOnly or SyncStatus.Modified,
            CreateSyncProvider.Lotw => !IsLotwExcluded(qso) && qso.LotwSyncStatus is
                LotwSyncStatus.LocalOnly or LotwSyncStatus.Queued or LotwSyncStatus.Modified or LotwSyncStatus.Failed,
            _ => throw new ArgumentOutOfRangeException(nameof(provider)),
        };
    }

    /// <summary>Applies the accepted result to the latest QSO.</summary>
    public static void Apply(QsoRecord current, UploadClaim claim, string? qrzLogid)
    {
        ArgumentNullException.ThrowIfNull(current);
        ArgumentNullException.ThrowIfNull(claim);
        var unchanged = SameOperatorContent(current, claim.AttemptedQso);
        if (claim.Provider == CreateSyncProvider.Qrz)
        {
            if (!IsValidQrzLogid(qrzLogid))
            {
                throw new InvalidOperationException("The QRZ log ID is invalid. Review the upload before retrying.");
            }
            ArgumentNullException.ThrowIfNull(qrzLogid);
            current.QrzLogid = qrzLogid;
            if (current.SyncStatus != SyncStatus.Conflict)
            {
                current.SyncStatus = unchanged && current.DeletedAt is null ? SyncStatus.Synced : SyncStatus.Modified;
            }
        }
        else
        {
            // The operator can exclude future uploads while this attempt is in flight.
            if (!IsLotwExcluded(current))
            {
                current.LotwSent = true;
                current.LotwSentStatus = QslStatus.Yes;
            }
            current.LotwSentDate = Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
            if (current.LotwSyncStatus is not (LotwSyncStatus.Confirmed or LotwSyncStatus.Conflict))
            {
                current.LotwSyncStatus = unchanged ? LotwSyncStatus.Uploaded : LotwSyncStatus.Modified;
            }
        }
    }

    private static bool SameOperatorContent(QsoRecord current, QsoRecord attempted)
    {
        var left = current.Clone();
        var right = attempted.Clone();
        RemoveEngineMetadata(left);
        RemoveEngineMetadata(right);
        return QsoRecordEquality.AreEqual(left, right);
    }

    private static void RemoveEngineMetadata(QsoRecord qso)
    {
        qso.ClearQrzLogid();
        qso.ClearQrzBookid();
        qso.SyncStatus = SyncStatus.LocalOnly;
        qso.ClearLotwSent();
        qso.ClearLotwReceived();
        qso.LotwSentStatus = QslStatus.Unspecified;
        qso.LotwReceivedStatus = QslStatus.Unspecified;
        qso.LotwSentDate = null;
        qso.LotwReceivedDate = null;
        qso.LotwSyncStatus = LotwSyncStatus.LocalOnly;
        qso.PendingRemoteDelete = false;
    }
}
