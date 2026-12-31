using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Text;
using Google.Protobuf.WellKnownTypes;
using QsoRipper.Domain;
using QsoRipper.Engine.Storage;

namespace QsoRipper.Engine.DotNet.Lotw;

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
    bool AcceptsStation(QsoRecord qso) => true;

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

internal sealed class LotwNotSentException : InvalidOperationException
{
    public LotwNotSentException() { }
    public LotwNotSentException(string message) : base(message) { }
    public LotwNotSentException(string message, Exception innerException) : base(message, innerException) { }
}

internal sealed class LotwClient : ILotwApi, IDisposable
{
    internal const string DefaultReportUrl = "https://lotw.arrl.org/lotwuser/lotwreport.adi";

    private static readonly HttpClientHandler ReportHandler = new()
    {
        AllowAutoRedirect = false,
        UseCookies = false,
        CheckCertificateRevocationList = true,
    };

    internal const string WrongStation = "Check the station callsign and location before LoTW upload.";
    private readonly StationProfile? _station;
    private readonly string _username;
    private readonly string _password;
    private readonly string _tqslPath;
    private readonly string _stationLocation;
    private readonly string? _certificatePassword;
    private readonly Uri _reportUrl;
    private readonly TimeSpan _timeout;
    private readonly HttpClient _httpClient;

    public LotwClient(ManagedLotwSettings settings, StationProfile? station, bool upload = true, bool download = true)
    {
        ArgumentNullException.ThrowIfNull(settings);
        _station = upload ? station?.Clone() : null;
        _username = download ? Required(settings.Username, "LoTW username is not configured.") : string.Empty;
        _password = download ? Required(settings.Password, "LoTW password is not configured.", trim: false) : string.Empty;
        _tqslPath = upload ? Required(settings.TqslPath, "TQSL executable is not configured.") : string.Empty;
        _stationLocation = upload ? Required(settings.StationLocation, "TQSL station location is not configured.") : string.Empty;
        _certificatePassword = upload ? Normalize(settings.CertificatePassword, trim: false) : null;
        var endpoint = download ? Normalize(settings.ReportUrl) ?? DefaultReportUrl : DefaultReportUrl;
        if (!Uri.TryCreate(endpoint, UriKind.Absolute, out var reportUrl) ||
            (reportUrl.Scheme != Uri.UriSchemeHttps &&
                !(reportUrl.Scheme == Uri.UriSchemeHttp && reportUrl.Host is "localhost" or "127.0.0.1" or "[::1]")) ||
            reportUrl.UserInfo.Length != 0 || reportUrl.Query.Length != 0 || reportUrl.Fragment.Length != 0)
        {
            throw new LotwConfigurationException("Use an HTTPS LoTW report URL without credentials or query parameters.");
        }
        _reportUrl = reportUrl;

        _timeout = TimeSpan.FromSeconds(settings.TimeoutSeconds is > 0 ? settings.TimeoutSeconds.Value : 60);
        _httpClient = new HttpClient(ReportHandler, disposeHandler: false) { Timeout = _timeout };
    }

    public bool AcceptsStation(QsoRecord qso)
    {
        if (_station is null || string.IsNullOrWhiteSpace(_station.StationCallsign) ||
            !string.Equals(qso.StationCallsign.Trim(), _station.StationCallsign.Trim(), StringComparison.OrdinalIgnoreCase))
        {
            return false;
        }
        if (qso.StationSnapshot is not { } saved)
        {
            return true;
        }
        var here = _station.Grid.Trim();
        var there = saved.Grid.Trim();
        return Compatible(saved.StationCallsign, _station.StationCallsign)
            && (here.StartsWith(there, StringComparison.OrdinalIgnoreCase) || there.StartsWith(here, StringComparison.OrdinalIgnoreCase))
            && (!saved.HasDxcc || !_station.HasDxcc || saved.Dxcc == _station.Dxcc)
            && Compatible(saved.State, _station.State)
            && Compatible(saved.County, _station.County);
    }

    private static bool Compatible(string saved, string active) =>
        string.IsNullOrWhiteSpace(saved) || string.IsNullOrWhiteSpace(active)
        || string.Equals(saved.Trim(), active.Trim(), StringComparison.OrdinalIgnoreCase);

    public async Task<int> UploadQsosAsync(IReadOnlyList<QsoRecord> qsos, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(qsos);
        if (qsos.Count == 0)
        {
            return 0;
        }

        var stagingDirectory = Path.Combine(Path.GetTempPath(), $"qsoripper-lotw-{Guid.NewGuid():N}");
        if (qsos.Any(qso => !AcceptsStation(qso) || !UploadClaimMetadata.IsEligible(qso, CreateSyncProvider.Lotw)))
        {
            throw new LotwNotSentException(WrongStation);
        }
        var started = false;
        try
        {
            Directory.CreateDirectory(stagingDirectory);
            var adifPath = Path.Combine(stagingDirectory, "qsoripper-lotw-upload.adi");
            await File.WriteAllBytesAsync(
                adifPath,
                ManagedAdifCodec.SerializeAdiQsos(qsos, includeHeader: true),
                cancellationToken).ConfigureAwait(false);

            using var process = new Process
            {
                StartInfo = BuildTqslStartInfo(adifPath),
            };
            started = process.Start();
            if (!started)
            {
                throw new LotwNotSentException("TQSL did not start.");
            }

            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            timeout.CancelAfter(_timeout);
            // Signer output can include the command line or contact data.
            var standardOutput = process.StandardOutput.BaseStream.CopyToAsync(Stream.Null, timeout.Token);
            var standardError = process.StandardError.BaseStream.CopyToAsync(Stream.Null, timeout.Token);
            try
            {
                await Task.WhenAll(process.WaitForExitAsync(timeout.Token), standardOutput, standardError).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
            {
                TryKill(process);
                throw new TimeoutException("TQSL timed out. Review the upload before you retry.");
            }

            if (process.ExitCode == 8)
            {
                throw new LotwNotSentException("TQSL processed no contacts. Check duplicates and certificate dates.");
            }
            if (process.ExitCode != 0)
            {
                throw new InvalidOperationException($"TQSL returned code {process.ExitCode}. Review the upload before you retry.");
            }

            return qsos.Count;
        }
        catch (Exception exception) when (!started && exception is System.ComponentModel.Win32Exception
            or InvalidOperationException or IOException or UnauthorizedAccessException or ArgumentException)
        {
            throw new LotwNotSentException("TQSL did not start. Check the executable and temporary folder.");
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
        if (_username.Length == 0)
        {
            throw new LotwConfigurationException("LoTW download is disabled.");
        }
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
            // Include the report body in the request timeout.
            response = await _httpClient.GetAsync(requestUri, HttpCompletionOption.ResponseContentRead, cancellationToken)
                .ConfigureAwait(false);
        }
        catch (Exception exception) when (exception is HttpRequestException or TaskCanceledException)
        {
            throw new InvalidOperationException("LoTW report request failed.");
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

            return LotwReport.Parse(text);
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
        startInfo.Environment.Remove("QSORIPPER_LOTW_PASSWORD");
        startInfo.Environment.Remove("QSORIPPER_LOTW_CERTIFICATE_PASSWORD");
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
    private const long MatchToleranceSeconds = 30 * 60;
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
                    if (!api.AcceptsStation(current))
                    {
                        errors++;
                        if (!errorMessages.Contains(LotwClient.WrongStation))
                        {
                            errorMessages.Add(LotwClient.WrongStation);
                        }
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
                        var count = await api.UploadQsosAsync(claims.Select(static claim => claim.AttemptedQso).ToArray(), cancellationToken).ConfigureAwait(false);
                        if (count != claims.Count)
                        {
                            throw new InvalidOperationException("LoTW did not confirm the complete upload batch.");
                        }
                        uploaded = count;
                        processed += uploaded;
                        accepted = true;
                    }
                    catch (Exception exception) when (exception is not OperationCanceledException)
                    {
                        errors += claims.Count;
                        errorMessages.Add(exception.Message);
                        if (exception is LotwNotSentException)
                        {
                            foreach (var claim in claims)
                            {
                                await store.FailUnsentLotwUploadAsync(claim).ConfigureAwait(false);
                            }
                        }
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

        string? highWater = null;
        if (download)
        {
            try
            {
                var metadata = await store.GetSyncMetadataAsync();
                highWater = metadata.LotwLastQsl;
                // LoTW can reuse another account query if the first request omits the date.
                var since = !fullSync && LotwReport.ValidWatermark(metadata.LotwLastQsl)
                    ? metadata.LotwLastQsl : "1970-01-01";
                var report = await api.FetchConfirmationsAsync(since, cancellationToken)
                    .ConfigureAwait(false);
                if (!report.Confirmations.All(PositiveConfirmation))
                {
                    throw new InvalidOperationException("The LoTW report contains an unconfirmed QSO.");
                }
                processed += report.Confirmations.Count;
                // A full download must not scan the entire log for each confirmation.
                var candidates = report.Confirmations.Count == 0 ? Enumerable.Empty<QsoRecord>() : localQsos;
                var byCall = candidates.ToLookup(static qso => qso.WorkedCallsign, StringComparer.OrdinalIgnoreCase);
                foreach (var confirmation in report.Confirmations)
                {
                    var matches = byCall[confirmation.WorkedCallsign].Where(local => MatchesConfirmation(local, confirmation)).ToArray();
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

                await store.UpdateProviderMetadataAsync(CreateSyncProvider.Lotw, metadata with
                {
                    LotwLastSync = DateTimeOffset.UtcNow,
                    LotwLastQsl = report.HighWater ?? metadata.LotwLastQsl,
                });
                highWater = report.HighWater ?? metadata.LotwLastQsl;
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
            if (UploadClaimMetadata.IsLotwExcluded(current))
            {
                throw new InvalidOperationException("This QSO excludes LoTW upload.");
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
            try
            {
                var count = await api.UploadQsosAsync([claim.AttemptedQso], cancellationToken).ConfigureAwait(false);
                if (count != 1)
                {
                    throw new InvalidOperationException("LoTW did not confirm the upload.");
                }
            }
            catch (LotwNotSentException)
            {
                await store.FailUnsentLotwUploadAsync(claim).ConfigureAwait(false);
                throw;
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
                    ?? current.LotwReceivedDate?.Clone();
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

    private static bool IsUploadPending(QsoRecord qso) =>
        UploadClaimMetadata.IsEligible(qso, CreateSyncProvider.Lotw);

    // ARRL reports QSL_RCVD. Older exports use LOTW_QSL_RCVD. A negative value wins.
    private static bool PositiveConfirmation(QsoRecord qso) =>
        qso.QslReceivedStatus is QslStatus.Unspecified or QslStatus.Yes
        && qso.LotwReceivedStatus is QslStatus.Unspecified or QslStatus.Yes
        && (!qso.HasLotwReceived || qso.LotwReceived)
        && (qso.QslReceivedStatus == QslStatus.Yes || qso.LotwReceivedStatus == QslStatus.Yes || qso.LotwReceived);

    private static bool MatchesConfirmation(QsoRecord local, QsoRecord confirmation) =>
        local.DeletedAt is null
        && confirmation.Band != Band.Unspecified
        && confirmation.Mode != Mode.Unspecified
        && local.Band == confirmation.Band
        && local.Mode == confirmation.Mode
        && (string.IsNullOrWhiteSpace(local.Submode) || string.IsNullOrWhiteSpace(confirmation.Submode)
            || string.Equals(local.Submode.Trim(), confirmation.Submode.Trim(), StringComparison.OrdinalIgnoreCase))
        && string.Equals(local.WorkedCallsign, confirmation.WorkedCallsign, StringComparison.OrdinalIgnoreCase)
        && !string.IsNullOrWhiteSpace(confirmation.WorkedCallsign)
        && local.UtcTimestamp is not null
        && confirmation.UtcTimestamp is not null
        && StationCallMatches(local, confirmation)
        && WithinTolerance(local.UtcTimestamp, confirmation.UtcTimestamp);

    private static bool WithinTolerance(Timestamp local, Timestamp remote)
    {
        // DateTimeOffset truncates nanoseconds at the edge of the 30-minute window.
        var seconds = (Int128)local.Seconds - remote.Seconds;
        return Int128.Abs(seconds * 1_000_000_000 + local.Nanos - remote.Nanos) <= MatchToleranceSeconds * 1_000_000_000;
    }

    private static bool StationCallMatches(QsoRecord local, QsoRecord confirmation)
    {
        var station = string.IsNullOrWhiteSpace(confirmation.StationCallsign)
            ? confirmation.ExtraFields.GetValueOrDefault("APP_LOTW_OWNCALL")
            : confirmation.StationCallsign;
        return !string.IsNullOrWhiteSpace(station)
            && string.Equals(local.StationCallsign, station.Trim(), StringComparison.OrdinalIgnoreCase);
    }

    private static void CopyMissingConfirmationFields(QsoRecord target, QsoRecord source)
    {
        if (string.IsNullOrWhiteSpace(target.WorkedGrid) && !string.IsNullOrWhiteSpace(source.WorkedGrid))
        {
            target.WorkedGrid = source.WorkedGrid.Trim();
            target.WorkedGridUnverified = ActivityReferences.NeedsWorkedLocation(target);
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
