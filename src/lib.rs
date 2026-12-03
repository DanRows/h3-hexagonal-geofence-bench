//! Clean-room Hexagonal Architecture (*Ports & Adapters*) spatial geofence index
//! backed by Uber H3 (Resolution 9) and lock-free concurrent hash maps (`DashMap`).
//!
//! Designed to model parcel-scale 2D exclusivity and vertical-envelope (multi-floor)
//! overlap guards without exposing proprietary schemas or production storage adapters.

use dashmap::DashMap;
use h3o::{CellIndex, LatLng, Resolution};
use std::collections::HashSet;
use thiserror::Error;

/// Default H3 resolution used for parcel-scale geofence indexing (~0.1 km² hexagons).
pub const PARCEL_RESOLUTION: Resolution = Resolution::Nine;

/// Geographic coordinate pair in decimal degrees (WGS84).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoPoint {
    pub lat: f64,
    pub lng: f64,
}

impl GeoPoint {
    /// Convert a WGS84 point to an H3 cell at the configured resolution.
    pub fn to_h3_cell(self, resolution: Resolution) -> Result<CellIndex, SpatialError> {
        if !self.lat.is_finite()
            || !self.lng.is_finite()
            || !(-90.0..=90.0).contains(&self.lat)
            || !(-180.0..=180.0).contains(&self.lng)
        {
            return Err(SpatialError::InvalidCoordinates {
                lat: self.lat,
                lng: self.lng,
            });
        }
        let ll = LatLng::new(self.lat, self.lng).map_err(|_| SpatialError::InvalidCoordinates {
            lat: self.lat,
            lng: self.lng,
        })?;
        Ok(ll.to_cell(resolution))
    }
}

/// Inclusive vertical floor envelope (e.g., for multi-story urban properties).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerticalRange {
    pub min_floor: i16,
    pub max_floor: i16,
}

impl VerticalRange {
    /// Construct a validated vertical floor range (`min_floor <= max_floor`).
    pub fn new(min_floor: i16, max_floor: i16) -> Result<Self, SpatialError> {
        if min_floor > max_floor {
            return Err(SpatialError::InvalidVerticalRange {
                min_floor,
                max_floor,
            });
        }
        Ok(Self {
            min_floor,
            max_floor,
        })
    }

    /// Returns `true` if two inclusive floor intervals intersect.
    #[inline]
    pub const fn overlaps(self, other: Self) -> bool {
        self.min_floor <= other.max_floor && other.min_floor <= self.max_floor
    }
}

/// Unique identifier of a registered spatial zone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ZoneId(pub String);

/// Domain errors for spatial registration and query boundaries.
#[derive(Debug, Error, PartialEq)]
pub enum SpatialError {
    #[error("invalid WGS84 coordinates (lat={lat}, lng={lng})")]
    InvalidCoordinates { lat: f64, lng: f64 },

    #[error("invalid vertical range (min_floor={min_floor} > max_floor={max_floor})")]
    InvalidVerticalRange { min_floor: i16, max_floor: i16 },

    #[error("zone cannot be registered with an empty H3 cell set")]
    EmptyCellSet,

    #[error("zone `{zone}` already registered")]
    DuplicateZoneId { zone: String },

    #[error("spatial overlap conflict with existing zone `{existing_zone}` on cell {cell}")]
    OverlapConflict {
        existing_zone: String,
        cell: CellIndex,
    },
}

/// Hexagonal Port defining spatial zone registration, lookup, and eviction.
pub trait SpatialIndex: Send + Sync {
    /// Register a zone covering `cells` and optional `vertical` floor envelope.
    fn register_zone(
        &self,
        id: ZoneId,
        cells: &[CellIndex],
        vertical: Option<VerticalRange>,
    ) -> Result<(), SpatialError>;

    /// Resolve all registered zones containing `point`.
    fn resolve_point(&self, point: GeoPoint) -> Result<Vec<ZoneId>, SpatialError>;

    /// Remove a zone from the index, returning `true` if it existed.
    fn remove_zone(&self, id: &ZoneId) -> bool;

    /// Total number of currently indexed zones.
    fn zone_count(&self) -> usize;
}

/// Lock-free H3 + `DashMap` adapter implementing [`SpatialIndex`].
///
/// Maintains a reverse index (`CellIndex -> Vec<(ZoneId, Option<VerticalRange>)>`)
/// for O(1)-amortized coordinate lookups and deterministic overlap checks.
#[derive(Debug)]
pub struct H3DashMapIndex {
    resolution: Resolution,
    zones: DashMap<ZoneId, Vec<CellIndex>>,
    cell_index: DashMap<CellIndex, Vec<(ZoneId, Option<VerticalRange>)>>,
}

impl Default for H3DashMapIndex {
    fn default() -> Self {
        Self::new(PARCEL_RESOLUTION)
    }
}

impl H3DashMapIndex {
    /// Create a new concurrent index configured for a fixed H3 resolution.
    pub fn new(resolution: Resolution) -> Self {
        Self {
            resolution,
            zones: DashMap::new(),
            cell_index: DashMap::new(),
        }
    }

    /// Configured H3 resolution of this index.
    pub const fn resolution(&self) -> Resolution {
        self.resolution
    }
}

fn envelopes_conflict(a: Option<VerticalRange>, b: Option<VerticalRange>) -> bool {
    match (a, b) {
        (Some(va), Some(vb)) => va.overlaps(vb),
        // If either zone occupies the full parcel column (no vertical slice), 2D cell overlap conflicts.
        _ => true,
    }
}

impl SpatialIndex for H3DashMapIndex {
    fn register_zone(
        &self,
        id: ZoneId,
        cells: &[CellIndex],
        vertical: Option<VerticalRange>,
    ) -> Result<(), SpatialError> {
        if cells.is_empty() {
            return Err(SpatialError::EmptyCellSet);
        }
        if self.zones.contains_key(&id) {
            return Err(SpatialError::DuplicateZoneId { zone: id.0 });
        }

        // Deduplicate cells so repeated inputs don't double-insert into the reverse index.
        let unique_cells: Vec<CellIndex> = {
            let mut seen = HashSet::with_capacity(cells.len());
            cells.iter().copied().filter(|c| seen.insert(*c)).collect()
        };

        // Pre-flight conflict check across all cells before mutating state.
        for &cell in &unique_cells {
            if let Some(existing_list) = self.cell_index.get(&cell) {
                for (existing_id, existing_vert) in existing_list.iter() {
                    if envelopes_conflict(vertical, *existing_vert) {
                        return Err(SpatialError::OverlapConflict {
                            existing_zone: existing_id.0.clone(),
                            cell,
                        });
                    }
                }
            }
        }

        for &cell in &unique_cells {
            self.cell_index
                .entry(cell)
                .or_default()
                .push((id.clone(), vertical));
        }

        self.zones.insert(id, unique_cells);

        Ok(())
    }

    fn resolve_point(&self, point: GeoPoint) -> Result<Vec<ZoneId>, SpatialError> {
        let cell = point.to_h3_cell(self.resolution)?;
        let matches = self
            .cell_index
            .get(&cell)
            .map(|entries| entries.iter().map(|(id, _)| id.clone()).collect())
            .unwrap_or_default();
        Ok(matches)
    }

    fn remove_zone(&self, id: &ZoneId) -> bool {
        let Some((_, cells)) = self.zones.remove(id) else {
            return false;
        };

        for cell in cells {
            let mut should_remove_bucket = false;
            if let Some(mut bucket) = self.cell_index.get_mut(&cell) {
                bucket.retain(|(existing_id, _)| existing_id != id);
                should_remove_bucket = bucket.is_empty();
            }
            if should_remove_bucket {
                self.cell_index.remove_if(&cell, |_, v| v.is_empty());
            }
        }

        true
    }

    fn zone_count(&self) -> usize {
        self.zones.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_point() -> GeoPoint {
        GeoPoint {
            lat: -34.6037,
            lng: -58.3816,
        }
    }

    #[test]
    fn registers_and_resolves_point_in_res9_cell() {
        let index = H3DashMapIndex::default();
        let point = sample_point();
        let cell = point.to_h3_cell(PARCEL_RESOLUTION).expect("valid coords");

        index
            .register_zone(ZoneId("zone-a".into()), &[cell], None)
            .expect("registration succeeds");

        let hits = index.resolve_point(point).expect("resolve succeeds");
        assert_eq!(hits, vec![ZoneId("zone-a".into())]);
        assert_eq!(index.zone_count(), 1);
    }

    #[test]
    fn rejects_2d_overlap_conflict() {
        let index = H3DashMapIndex::default();
        let cell = sample_point()
            .to_h3_cell(PARCEL_RESOLUTION)
            .expect("valid coords");

        index
            .register_zone(ZoneId("zone-a".into()), &[cell], None)
            .expect("first zone succeeds");

        let err = index
            .register_zone(ZoneId("zone-b".into()), &[cell], None)
            .expect_err("overlapping 2D parcel must fail");

        assert_eq!(
            err,
            SpatialError::OverlapConflict {
                existing_zone: "zone-a".into(),
                cell
            }
        );
    }

    #[test]
    fn allows_disjoint_vertical_floors_on_same_h3_cell() {
        let index = H3DashMapIndex::default();
        let point = sample_point();
        let cell = point.to_h3_cell(PARCEL_RESOLUTION).expect("valid coords");

        let floors_1_to_3 = VerticalRange::new(1, 3).expect("valid range");
        let floors_4_to_6 = VerticalRange::new(4, 6).expect("valid range");

        index
            .register_zone(ZoneId("unit-low".into()), &[cell], Some(floors_1_to_3))
            .expect("low envelope succeeds");
        index
            .register_zone(ZoneId("unit-high".into()), &[cell], Some(floors_4_to_6))
            .expect("disjoint high envelope succeeds");

        let hits = index.resolve_point(point).expect("resolve succeeds");
        assert_eq!(hits.len(), 2);
        assert_eq!(index.zone_count(), 2);
    }

    #[test]
    fn rejects_overlapping_vertical_floors_on_same_h3_cell() {
        let index = H3DashMapIndex::default();
        let cell = sample_point()
            .to_h3_cell(PARCEL_RESOLUTION)
            .expect("valid coords");

        let floors_1_to_4 = VerticalRange::new(1, 4).expect("valid range");
        let floors_4_to_8 = VerticalRange::new(4, 8).expect("valid range");

        index
            .register_zone(ZoneId("unit-a".into()), &[cell], Some(floors_1_to_4))
            .expect("first envelope succeeds");

        let err = index
            .register_zone(ZoneId("unit-b".into()), &[cell], Some(floors_4_to_8))
            .expect_err("floor 4 overlap must fail");

        assert!(matches!(err, SpatialError::OverlapConflict { .. }));
    }

    #[test]
    fn evicts_zone_cleanly_allowing_reregistration() {
        let index = H3DashMapIndex::default();
        let point = sample_point();
        let cell = point.to_h3_cell(PARCEL_RESOLUTION).expect("valid coords");

        index
            .register_zone(ZoneId("ephemeral".into()), &[cell], None)
            .expect("register succeeds");
        assert!(index.remove_zone(&ZoneId("ephemeral".into())));
        assert_eq!(index.zone_count(), 0);
        assert!(index.resolve_point(point).expect("resolve").is_empty());

        index
            .register_zone(ZoneId("replacement".into()), &[cell], None)
            .expect("cell is free after eviction");
        assert_eq!(index.zone_count(), 1);
    }
}
