using QsoRipper.Domain;
using QsoRipper.Services;

namespace QsoRipper.Engine.DotNet;

internal sealed partial class ManagedEngineState
{
    private (StationProfile Base, ActivityLocation Site)? _activity;

    internal ActiveStationContext SelectActivity(ActivityLocation? site)
    {
        lock (_gate)
        {
            if (ActiveActivationNoLock() is not null)
            {
                throw new InvalidOperationException("Stop the active session before changing the temporary location.");
            }
            _activity = site is null ? null : (GetBaseProfileNoLock() ?? throw new NoActiveStationProfileException(), site.Clone());
            return BuildActiveStationContextNoLock();
        }
    }

    private void CheckActivityProfileNoLock()
    {
        if (_activity is { } active && !active.Base.Equals(GetBaseProfileNoLock()))
        {
            _activity = null;
        }
    }

    private StationProfile? GetEffectiveActiveProfileNoLock() => ActiveActivationNoLock() is { } session
        ? ActivationRules.EffectiveProfile(session) : GetTemporaryProfileNoLock();

    private StationProfile? GetTemporaryProfileNoLock()
    {
        if (_activity is not { } active)
        {
            return GetBaseProfileNoLock();
        }

        // A portable site cannot inherit the home county, zones or country.
        var profile = new StationProfile
        {
            StationCallsign = active.Base.StationCallsign,
            Latitude = active.Site.Coordinates.Latitude,
            Longitude = active.Site.Coordinates.Longitude,
            Grid = active.Site.Grid,
        };
        if (active.Base.HasProfileName)
        {
            profile.ProfileName = active.Base.ProfileName;
        }
        if (active.Base.HasOperatorCallsign)
        {
            profile.OperatorCallsign = active.Base.OperatorCallsign;
        }
        if (active.Base.HasOperatorName)
        {
            profile.OperatorName = active.Base.OperatorName;
        }
        return profile;
    }

    private void ApplyStationContextNoLock(QsoRecord qso)
    {
        qso.ClearActivationSessionId();
        if (ActiveActivationNoLock() is { } session)
        {
            ActivationRules.Link(qso, session, replace: false);
            qso.StationSnapshot = session.StationSnapshot.Clone();
            qso.StationCallsign = session.StationSnapshot.StationCallsign;
            return;
        }
        ManagedQsoParity.MaterializeStationSnapshotForCreate(qso, GetTemporaryProfileNoLock());
        if (_activity is not { } active || qso.StationSnapshot is not { } snapshot)
        {
            return;
        }
        var site = active.Site;
        snapshot.ActivityLocation = site.Clone();
        if (site.HasAltitudeMeters)
        {
            snapshot.AltitudeMeters = site.AltitudeMeters;
        }
        if (site.Program == ActivityProgram.Pota && qso.MyPotaRefs.Count == 0)
        {
            qso.MyPotaRefs.Add(site.Reference);
        }
        if (site.Program == ActivityProgram.Sota && !qso.HasMySotaRef)
        {
            qso.MySotaRef = site.Reference;
        }
    }
}
