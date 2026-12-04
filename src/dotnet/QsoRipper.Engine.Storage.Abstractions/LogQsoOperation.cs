using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage;

/// <summary>The provider for a create operation sync.</summary>
public enum CreateSyncProvider
{
    Qrz,
    Lotw,
}

/// <summary>The durable result of a create operation.</summary>
public sealed record LogQsoOperation(ReadOnlyMemory<byte> RequestDigest, string LocalId, int QrzSyncState,
    int LotwSyncState, string? QrzLogid, QsoRecord? Qso);

/// <summary>The result of an atomic create request.</summary>
public sealed record LogQsoOnceInsertResult(LogQsoOperation Operation, bool Inserted);

/// <summary>The request targets a different logbook.</summary>
public sealed class LogbookIdentityMismatchException : InvalidOperationException
{
    public LogbookIdentityMismatchException() : base("The logbook identity does not match.") { }
    public LogbookIdentityMismatchException(string message) : base(message) { }
    public LogbookIdentityMismatchException(string message, Exception innerException) : base(message, innerException) { }
}

/// <summary>The operation ID belongs to a different request.</summary>
public sealed class LogQsoOperationMismatchException : InvalidOperationException
{
    public LogQsoOperationMismatchException() : base("The operation ID belongs to a different request.") { }
    public LogQsoOperationMismatchException(string message) : base(message) { }
    public LogQsoOperationMismatchException(string message, Exception innerException) : base(message, innerException) { }
}
