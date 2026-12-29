//! Immutable search index. Refresh can replace the snapshot during a query.

use qsoripper_core::geodesy::{distance_km, initial_bearing_deg, maidenhead_to_geopoint};
use qsoripper_core::proto::qsoripper::domain::{
    ActivityCatalogSnapshot, ActivityLocation, GeoPoint, NearbyActivity, StationProfile,
};

pub(super) struct Index {
    pub(super) snapshot: ActivityCatalogSnapshot,
    names: Vec<String>,
}

impl Index {
    pub(super) fn new(snapshot: ActivityCatalogSnapshot) -> Self {
        let names = snapshot
            .locations
            .iter()
            .map(|s| s.display_name.to_lowercase())
            .collect();
        Self { snapshot, names }
    }

    fn project(&self, site: &ActivityLocation) -> ActivityLocation {
        ActivityLocation {
            source: self.snapshot.source.clone(),
            source_version: self.snapshot.source_version.clone(),
            ..site.clone()
        }
    }

    pub(super) fn lookup(&self, reference: &str) -> Option<ActivityLocation> {
        let (key, qualifier) = reference
            .split_once('@')
            .map_or((reference, None), |(k, v)| (k, Some(v)));
        let locations = &self.snapshot.locations;
        let position = locations
            .binary_search_by(|s| s.reference.as_str().cmp(key))
            .ok()?;
        let site = locations.get(position)?;
        if qualifier.is_some_and(|q| {
            !site
                .region
                .split(',')
                .any(|r| q.eq_ignore_ascii_case(r.trim()))
        }) {
            return None;
        }
        let mut result = self.project(site);
        reference.clone_into(&mut result.reference);
        Some(result)
    }

    pub(super) fn search(&self, query: &str, limit: usize) -> Vec<ActivityLocation> {
        let prefix = query.to_ascii_uppercase();
        let needle = query.to_lowercase();
        let locations = &self.snapshot.locations;
        let mut results = Vec::with_capacity(limit);
        if let Some(exact) = self.lookup(&prefix) {
            results.push(exact);
        }
        let start = locations.partition_point(|s| s.reference < prefix);
        for site in locations
            .iter()
            .skip(start)
            .take_while(|s| s.reference.starts_with(&prefix))
        {
            if results.len() == limit {
                return results;
            }
            if site.reference != prefix {
                results.push(self.project(site));
            }
        }
        for (site, name) in locations.iter().zip(&self.names) {
            if results.len() == limit {
                break;
            }
            if !site.reference.starts_with(&prefix) && name.contains(&needle) {
                results.push(self.project(site));
            }
        }
        results
    }

    pub(super) fn nearby(
        &self,
        origin: &GeoPoint,
        radius: f64,
        limit: usize,
    ) -> Vec<NearbyActivity> {
        let mut nearest = Vec::new();
        for site in &self.snapshot.locations {
            let Some(point) = &site.coordinates else {
                continue;
            };
            if (point.latitude - origin.latitude).abs() * 111.0 > radius {
                continue;
            }
            let distance = distance_km(origin, point);
            if distance <= radius {
                nearest.push((distance, site, point));
            }
        }
        nearest.sort_unstable_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.reference.cmp(&b.1.reference))
        });
        nearest
            .into_iter()
            .take(limit)
            .map(|(distance, site, point)| NearbyActivity {
                location: Some(self.project(site)),
                distance_km: distance,
                bearing_degrees: initial_bearing_deg(origin, point),
            })
            .collect()
    }
}

pub(crate) fn station_origin(station: &StationProfile) -> Option<GeoPoint> {
    if let (Some(latitude), Some(longitude)) = (station.latitude, station.longitude) {
        return Some(GeoPoint {
            latitude,
            longitude,
        });
    }
    maidenhead_to_geopoint(station.grid.as_deref()?).ok()
}
