using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;

namespace QsoRipper.Engine.DotNet.Lotw;

internal sealed record LotwReport(IReadOnlyList<QsoRecord> Confirmations, string? HighWater);

internal sealed record LotwSyncResult(
    int TotalRecords,
    int ProcessedRecords,
    int UploadedRecords,
    int ConfirmedRecords,
    int UnmatchedRecords,
    int ConflictRecords,
    int ErrorRecords,
    string? ConfirmationHighWater,
    string? ErrorSummary);

internal interface ILotwApi
{
    Task<int> UploadQsosAsync(IReadOnlyList<QsoRecord> qsos, CancellationToken cancellationToken);

    Task<LotwReport> FetchConfirmationsAsync(string? since, CancellationToken cancellationToken);
}

internal sealed class LotwConfigurationException : InvalidOperationException
{
    public LotwConfigurationException()
    {
    }

    public LotwConfigurationException(string message)
        : base(message)
    {
    }

    public LotwConfigurationException(string message, Exception innerException)
        : base(message, innerException)
    {
    }
}

internal sealed class LotwClient : ILotwApi, IDisposable
{
    internal const string DefaultReportUrl = "https://lotw.arrl.org/lotwuser/lotwreport.adi";

    private static readonly Regex HighWaterRegex = new(
        @"<APP_LOTW_LASTQSL(?::\d+)?(?:\:[^>]*)?>(?<value>[^<\r\n]*)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    private readonly string _username;
    private readonly string _password;
    private readonly string _tqslPath;
    private readonly string _stationLocation;
    private readonly string? _certificatePassword;
    private readonly Uri _reportUrl;
    private readonly TimeSpan _timeout;
    private readonly HttpClient _httpClient;

    public LotwClient(ManagedLotwSettings settings)
    {
        ArgumentNullException.ThrowIfNull(settings);
        _username = Required(settings.Username, "LoTW username is not configured.");
        _password = Required(settings.Password, "LoTW password is not configured.", trim: false);
        _tqslPath = Required(settings.TqslPath, "TQSL executable is not configured.");
        _stationLocation = Required(settings.StationLocation, "TQSL station location is not configured.");
        _certificatePassword = Normalize(settings.CertificatePassword, trim: false);
        if (!Uri.TryCreate(Normalize(settings.ReportUrl) ?? DefaultReportUrl, UriKind.Absolute, out var reportUrl))
        {
            throw new LotwConfigurationException("LoTW report URL is invalid.");
        }
        _reportUrl = reportUrl;

        _timeout = TimeSpan.FromSeconds(settings.TimeoutSeconds is > 0 ? settings.TimeoutSeconds.Value : 60);
        _httpClient = new HttpClient { Timeout = _timeout };
    }

    public async Task<int> UploadQsosAsync(IReadOnlyList<QsoRecord> qsos, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(qsos);
        if (qsos.Count == 0)
        {
            return 0;
        }

        var stagingDirectory = Path.Combine(Path.GetTempPath(), $"qsoripper-lotw-{Guid.NewGuid():N}");
        Directory.CreateDirectory(stagingDirectory);
        try
        {
            var adifPath = Path.Combine(stagingDirectory, "qsoripper-lotw-upload.adi");
            await File.WriteAllBytesAsync(
                adifPath,
                ManagedAdifCodec.SerializeAdiQsos(qsos, includeHeader: true),
                cancellationToken).ConfigureAwait(false);

            using var process = new Process
            {
                StartInfo = BuildTqslStartInfo(adifPath),
            };
            try
            {
                if (!process.Start())
                {
                    throw new InvalidOperationException("TQSL did not start.");
                }
            }
            catch (Exception exception) when (exception is System.ComponentModel.Win32Exception or InvalidOperationException)
            {
                throw new InvalidOperationException("TQSL did not start.", exception);
            }

            var standardOutput = process.StandardOutput.ReadToEndAsync(cancellationToken);
            var standardError = process.StandardError.ReadToEndAsync(cancellationToken);
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            timeout.CancelAfter(_timeout);
            try
            {
                await process.WaitForExitAsync(timeout.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
            {
                TryKill(process);
                throw new TimeoutException("TQSL timed out.");
            }

            var output = await standardOutput.ConfigureAwait(false);
            var error = await standardError.ConfigureAwait(false);
            if (process.ExitCode != 0)
            {
                throw new InvalidOperationException($"TQSL upload failed: {SafeProcessDetail(error, output)}");
            }

            return qsos.Count;
        }
        finally
        {
            try
            {
                Directory.Delete(stagingDirectory, recursive: true);
            }
            catch (IOException)
            {
            }
            catch (UnauthorizedAccessException)
            {
            }
        }
    }

    public async Task<LotwReport> FetchConfirmationsAsync(string? since, CancellationToken cancellationToken)
    {
        var query = new Dictionary<string, string>
        {
            ["login"] = _username,
            ["password"] = _password,
            ["qso_query"] = "1",
            ["qso_qsl"] = "yes",
            ["qso_qsldetail"] = "yes",
            ["qso_mydetail"] = "yes",
            ["qso_withown"] = "yes",
        };
        if (!string.IsNullOrWhiteSpace(since))
        {
            query["qso_qslsince"] = since.Trim();
        }

        var requestUri = BuildRequestUri(query);
        HttpResponseMessage response;
        try
        {
            response = await _httpClient.GetAsync(requestUri, HttpCompletionOption.ResponseHeadersRead, cancellationToken)
                .ConfigureAwait(false);
        }
        catch (Exception exception) when (exception is HttpRequestException or TaskCanceledException)
        {
            throw new InvalidOperationException("LoTW report request failed.", exception);
        }

        using (response)
        {
            if (response.StatusCode is HttpStatusCode.Unauthorized or HttpStatusCode.Forbidden)
            {
                throw new InvalidOperationException("LoTW authentication failed.");
            }
            if (!response.IsSuccessStatusCode)
            {
                throw new InvalidOperationException(
                    $"LoTW report request returned HTTP {(int)response.StatusCode}.");
            }

            var payload = await response.Content.ReadAsByteArrayAsync(cancellationToken).ConfigureAwait(false);
            var text = Encoding.UTF8.GetString(payload);
            if (LooksLikeAuthenticationFailure(text))
            {
                throw new InvalidOperationException("LoTW authentication failed.");
            }

            return new LotwReport(
                ManagedAdifCodec.ParseAdiQsos(payload),
                Normalize(HighWaterRegex.Match(text).Groups["value"].Value));
        }
    }

    public void Dispose() => _httpClient.Dispose();

    private ProcessStartInfo BuildTqslStartInfo(string adifPath)
    {
        var startInfo = new ProcessStartInfo
        {
            FileName = _tqslPath,
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        startInfo.ArgumentList.Add("-a");
        startInfo.ArgumentList.Add("compliant");
        startInfo.ArgumentList.Add("-d");
        startInfo.ArgumentList.Add("-l");
        startInfo.ArgumentList.Add(_stationLocation);
        if (_certificatePassword is not null)
        {
            startInfo.ArgumentList.Add("-p");
            startInfo.ArgumentList.Add(_certificatePassword);
        }
        startInfo.ArgumentList.Add("-u");
        startInfo.ArgumentList.Add(adifPath);
        startInfo.ArgumentList.Add("-x");
        return startInfo;
    }

    private Uri BuildRequestUri(IReadOnlyDictionary<string, string> query)
    {
        var builder = new UriBuilder(_reportUrl)
        {
            Query = string.Join("&", query.Select(static pair =>
                $"{Uri.EscapeDataString(pair.Key)}={Uri.EscapeDataString(pair.Value)}")),
        };
        return builder.Uri;
    }

    private static bool LooksLikeAuthenticationFailure(string payload) =>
        payload.Contains("<!DOCTYPE html", StringComparison.OrdinalIgnoreCase)
        || payload.Contains("<html", StringComparison.OrdinalIgnoreCase)
        || payload.Contains("password", StringComparison.OrdinalIgnoreCase)
            && payload.Contains("login", StringComparison.OrdinalIgnoreCase);

    private string SafeProcessDetail(params string[] values)
    {
        var detail = values
            .SelectMany(static value => value.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries))
            .Select(static value => value.Trim())
            .FirstOrDefault(static value => value.Length > 0);
        if (detail is null)
        {
            return "TQSL returned an error.";
        }

        foreach (var secret in new[] { _password, _certificatePassword })
        {
            if (!string.IsNullOrEmpty(secret))
            {
                detail = detail.Replace(secret, "[REDACTED]", StringComparison.Ordinal);
            }
        }
        return detail[..Math.Min(detail.Length, 500)];
    }

    private static void TryKill(Process process)
    {
        try
        {
            process.Kill(entireProcessTree: true);
        }
        catch (InvalidOperationException)
        {
        }
    }

    private static string Required(string? value, string message, bool trim = true) =>
        Normalize(value, trim) ?? throw new LotwConfigurationException(message);

    private static string? Normalize(string? value, bool trim = true)
    {
        if (string.IsNullOrWhiteSpace(value))
        {
            return null;
        }
        return trim ? value.Trim() : value;
    }
}

internal sealed class LotwSyncEngine(
    ILotwApi api,
    ILogbookStore store,
    QsoUploadLocks? sharedUploadLocks = null)
{
    private const double MatchToleranceMinutes = 30;
    private readonly QsoUploadLocks _uploadLocks = sharedUploadLocks ?? new();

    public async Task<LotwSyncResult> SyncAsync(
        bool fullSync,
        bool upload,
        bool download,
        CancellationToken cancellationToken)
    {
        var localQsos = await store.ListQsosAsync(new QsoListQuery { Sort = QsoSortOrder.OldestFirst });
        var uploaded = 0;
        var confirmed = 0;
        var unmatched = 0;
        var conflicts = 0;
        var errors = 0;
        var processed = 0;
        var errorMessages = new List<string>();

        if (upload)
        {
            var candidates = localQsos.Where(IsUploadPending).OrderBy(static qso => qso.LocalId, StringComparer.Ordinal).ToArray();
            var heldLocks = new List<SemaphoreSlim>(candidates.Length);
            var guards = new List<IDisposable>(candidates.Length);
            try
            {
                foreach (var uploadLock in _uploadLocks.GetBatch(candidates.Select(static qso => qso.LocalId)))
                {
                    await uploadLock.WaitAsync(cancellationToken).ConfigureAwait(false);
                    heldLocks.Add(uploadLock);
                }
                var claims = new List<UploadClaim>(candidates.Length);
                var logbookIdentity = await store.GetLogbookIdentityAsync().ConfigureAwait(false);
                var stripeStates = new Dictionary<byte, bool>();
                foreach (var candidate in candidates)
                {
                    var stripe = UploadGuardStripe.Get(logbookIdentity, CreateSyncProvider.Lotw, candidate.LocalId);
                    if (!stripeStates.TryGetValue(stripe, out var acquired))
                    {
                        var guard = await store.TryAcquireUploadGuardAsync(candidate.LocalId, CreateSyncProvider.Lotw).ConfigureAwait(false);
                        acquired = guard is not null;
                        stripeStates.Add(stripe, acquired);
                        if (guard is not null)
                        {
                            guards.Add(guard);
                        }
                    }
                    if (!acquired)
                    {
                        errors++;
                        errorMessages.Add("A LoTW upload is already in progress.");
                        continue;
                    }
                    var current = await store.GetQsoAsync(candidate.LocalId).ConfigureAwait(false);
                    if (current is null || current.DeletedAt is not null || !IsUploadPending(current))
                    {
                        continue;
                    }
                    if (await store.HasUnresolvedCreateSyncAsync(current.LocalId, CreateSyncProvider.Lotw).ConfigureAwait(false))
                    {
                        errors++;
                        const string unresolved = "Some LoTW uploads have an unknown result and need review.";
                        if (!errorMessages.Contains(unresolved))
                        {
                            errorMessages.Add(unresolved);
                        }
                        continue;
                    }
                    var claim = await store.BeginUploadClaimAsync(current, CreateSyncProvider.Lotw, null).ConfigureAwait(false);
                    if (claim is null)
                    {
                        errors++;
                        errorMessages.Add("A LoTW upload needs review or is no longer eligible.");
                        continue;
                    }
                    claims.Add(claim);
                }
                if (claims.Count > 0)
                {
                    var accepted = false;
                    try
                    {
                        uploaded = await api.UploadQsosAsync(claims.Select(static claim => claim.AttemptedQso).ToArray(), cancellationToken).ConfigureAwait(false);
                        if (uploaded != claims.Count)
                        {
                            throw new InvalidOperationException("LoTW did not confirm the complete upload batch.");
                        }
                        processed += uploaded;
                        accepted = true;
                    }
                    catch (Exception exception) when (exception is not OperationCanceledException)
                    {
                        errors += claims.Count;
                        errorMessages.Add(exception.Message);
                    }
                    if (accepted)
                    {
                        foreach (var claim in claims)
                        {
                            try
                            {
                                await store.CompleteUploadClaimAsync(claim, null).ConfigureAwait(false);
                            }
                            catch (Exception exception) when (exception is not OperationCanceledException)
                            {
                                errors++;
                                errorMessages.Add(exception.Message);
                            }
                        }
                    }
                }
            }
            finally
            {
                foreach (var guard in guards)
                {
                    guard.Dispose();
                }
                foreach (var uploadLock in heldLocks)
                {
                    uploadLock.Release();
                }
            }
        }

        var metadata = await store.GetSyncMetadataAsync();
        var highWater = metadata.LotwLastQsl;
        if (download)
        {
            try
            {
                var report = await api.FetchConfirmationsAsync(fullSync ? null : metadata.LotwLastQsl, cancellationToken)
                    .ConfigureAwait(false);
                highWater = report.HighWater ?? metadata.LotwLastQsl;
                processed += report.Confirmations.Count;
                foreach (var confirmation in report.Confirmations)
                {
                    var matches = localQsos.Where(local => MatchesConfirmation(local, confirmation)).ToArray();
                    if (matches.Length == 0)
                    {
                        unmatched++;
                    }
                    else if (matches.Length == 1)
                    {
                        switch (await ApplyConfirmationAsync(matches[0], confirmation, ambiguous: false).ConfigureAwait(false))
                        {
                            case ConfirmationResult.Confirmed:
                                confirmed++;
                                break;
                            case ConfirmationResult.Unmatched:
                                unmatched++;
                                break;
                            case ConfirmationResult.Conflict:
                                conflicts++;
                                break;
                        }
                    }
                    else
                    {
                        conflicts++;
                        foreach (var match in matches)
                        {
                            await ApplyConfirmationAsync(match, confirmation, ambiguous: true).ConfigureAwait(false);
                        }
                    }
                }

                await store.UpsertSyncMetadataAsync(metadata with
                {
                    LotwLastSync = DateTimeOffset.UtcNow,
                    LotwLastQsl = highWater,
                });
            }
            catch (Exception exception) when (exception is not OperationCanceledException)
            {
                errors++;
                errorMessages.Add(exception.Message);
            }
        }

        return new LotwSyncResult(
            localQsos.Count,
            processed,
            uploaded,
            confirmed,
            unmatched,
            conflicts,
            errors,
            highWater,
            errorMessages.Count == 0 ? null : string.Join(" ", errorMessages));
    }

    public async Task UploadSingleAsync(QsoRecord snapshot, CancellationToken cancellationToken, string? createOperationId = null)
    {
        var uploadLock = _uploadLocks.Get(snapshot.LocalId);
        await uploadLock.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            using var guard = await store.TryAcquireUploadGuardAsync(snapshot.LocalId, CreateSyncProvider.Lotw).ConfigureAwait(false)
                ?? throw new InvalidOperationException("A LoTW upload is already in progress.");
            var current = await store.GetQsoAsync(snapshot.LocalId).ConfigureAwait(false)
                ?? throw new InvalidOperationException("The QSO no longer exists.");
            if (current.DeletedAt is not null)
            {
                throw new InvalidOperationException("The QSO was deleted.");
            }
            if (createOperationId is null &&
                await store.HasUnresolvedCreateSyncAsync(current.LocalId, CreateSyncProvider.Lotw).ConfigureAwait(false))
            {
                throw new InvalidOperationException("The previous LoTW upload has an unknown result. Resolve it before uploading again.");
            }
            if (!IsUploadPending(current))
            {
                if (createOperationId is not null)
                {
                    throw new InvalidOperationException("The LoTW create upload needs review because its local status changed.");
                }
                return;
            }
            var claim = await store.BeginUploadClaimAsync(current, CreateSyncProvider.Lotw, createOperationId).ConfigureAwait(false)
                ?? throw new InvalidOperationException("The LoTW upload needs review or is no longer eligible.");
            var count = await api.UploadQsosAsync([claim.AttemptedQso], cancellationToken).ConfigureAwait(false);
            if (count != 1)
            {
                throw new InvalidOperationException("LoTW did not confirm the upload.");
            }
            await store.CompleteUploadClaimAsync(claim, null).ConfigureAwait(false);
        }
        finally
        {
            uploadLock.Release();
        }
    }

    private enum ConfirmationResult { Confirmed, Unmatched, Conflict }

    private async Task<ConfirmationResult> ApplyConfirmationAsync(QsoRecord snapshot, QsoRecord confirmation, bool ambiguous)
    {
        for (var attempt = 0; attempt < 3; attempt++)
        {
            var current = await store.GetQsoAsync(snapshot.LocalId);
            // The operator can correct the callsign during the download or a retry.
            if (current is null || !MatchesConfirmation(current, confirmation))
            {
                return ConfirmationResult.Unmatched;
            }

            var replacement = current.Clone();
            if (ambiguous)
            {
                replacement.LotwSyncStatus = LotwSyncStatus.Conflict;
            }
            else
            {
                replacement.LotwReceived = true;
                replacement.LotwReceivedStatus = QslStatus.Yes;
                replacement.LotwReceivedDate = confirmation.LotwReceivedDate?.Clone()
                    ?? confirmation.QslReceivedDate?.Clone()
                    ?? Timestamp.FromDateTimeOffset(DateTimeOffset.UtcNow);
                replacement.LotwSyncStatus = LotwSyncStatus.Confirmed;
                CopyMissingConfirmationFields(replacement, confirmation);
            }
            if (await store.UpdateQsoIfUnchangedAsync(current, replacement))
            {
                return ambiguous ? ConfirmationResult.Conflict : ConfirmationResult.Confirmed;
            }
        }
        return ConfirmationResult.Conflict;
    }

    private static bool IsUploadPending(QsoRecord qso) => qso.LotwSyncStatus is
        LotwSyncStatus.LocalOnly or LotwSyncStatus.Queued or LotwSyncStatus.Modified or LotwSyncStatus.Failed;

    private static bool MatchesConfirmation(QsoRecord local, QsoRecord confirmation) =>
        local.DeletedAt is null
        && local.Band == confirmation.Band
        && local.Mode == confirmation.Mode
        && string.Equals(local.WorkedCallsign, confirmation.WorkedCallsign, StringComparison.OrdinalIgnoreCase)
        && !string.IsNullOrWhiteSpace(confirmation.WorkedCallsign)
        && local.UtcTimestamp is not null
        && confirmation.UtcTimestamp is not null
        && StationCallMatches(local, confirmation)
        && Math.Abs((local.UtcTimestamp.ToDateTimeOffset() - confirmation.UtcTimestamp.ToDateTimeOffset()).TotalMinutes) <= MatchToleranceMinutes;

    private static bool StationCallMatches(QsoRecord local, QsoRecord confirmation)
    {
        confirmation.ExtraFields.TryGetValue("OPERATOR", out var reportOperator);
        var reportCall = FirstValue(confirmation.StationCallsign, confirmation.OwnerCallsign, reportOperator);
        return reportCall is not null
            && (string.Equals(local.StationCallsign, reportCall, StringComparison.OrdinalIgnoreCase)
            || string.Equals(local.OwnerCallsign, reportCall, StringComparison.OrdinalIgnoreCase)
            || local.ExtraFields.TryGetValue("OPERATOR", out var localOperator)
                && string.Equals(localOperator, reportCall, StringComparison.OrdinalIgnoreCase));
    }

    private static string? FirstValue(params string[] values) =>
        values.FirstOrDefault(static value => !string.IsNullOrWhiteSpace(value))?.Trim();

    private static void CopyMissingConfirmationFields(QsoRecord target, QsoRecord source)
    {
        if (string.IsNullOrWhiteSpace(target.WorkedGrid) && !string.IsNullOrWhiteSpace(source.WorkedGrid))
        {
            target.WorkedGrid = source.WorkedGrid.Trim();
            target.WorkedGridUnverified = target.WorkedCallsign.Contains('/', StringComparison.Ordinal);
        }
        if (target.WorkedDxcc == 0 && source.WorkedDxcc != 0)
        {
            target.WorkedDxcc = source.WorkedDxcc;
        }
        if (string.IsNullOrWhiteSpace(target.WorkedCountry) && !string.IsNullOrWhiteSpace(source.WorkedCountry))
        {
            target.WorkedCountry = source.WorkedCountry;
        }
        if (string.IsNullOrWhiteSpace(target.WorkedState) && !string.IsNullOrWhiteSpace(source.WorkedState))
        {
            target.WorkedState = source.WorkedState;
        }
        if (string.IsNullOrWhiteSpace(target.WorkedCounty) && !string.IsNullOrWhiteSpace(source.WorkedCounty))
        {
            target.WorkedCounty = source.WorkedCounty;
        }
        if (target.WorkedCqZone == 0 && source.WorkedCqZone != 0)
        {
            target.WorkedCqZone = source.WorkedCqZone;
        }
        if (target.WorkedItuZone == 0 && source.WorkedItuZone != 0)
        {
            target.WorkedItuZone = source.WorkedItuZone;
        }
    }
}
