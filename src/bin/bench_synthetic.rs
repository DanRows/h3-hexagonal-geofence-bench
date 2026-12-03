//! Clean-room synthetic throughput and lookup-latency benchmark for `H3DashMapIndex`.

use h3_hexagonal_geofence_bench::{
    GeoPoint, H3DashMapIndex, SpatialIndex, ZoneId, PARCEL_RESOLUTION,
};
use h3o::{CellIndex, LatLng};
use std::hint::black_box;
use std::time::Instant;

const ZONE_TARGET: usize = 1_000;
const LOOKUP_ITERATIONS: usize = 50_000;

fn main() {
    let index = H3DashMapIndex::new(PARCEL_RESOLUTION);
    let seed = GeoPoint {
        lat: -34.6037,
        lng: -58.3816,
    }
    .to_h3_cell(PARCEL_RESOLUTION)
    .expect("valid seed coordinate");

    // Generate >1,000 distinct Resolution-9 H3 cells around the seed coordinate.
    let disk: Vec<CellIndex> = seed.grid_disk::<Vec<_>>(20);
    assert!(
        disk.len() >= ZONE_TARGET,
        "expected >= {ZONE_TARGET} cells in grid disk, got {}",
        disk.len()
    );

    let reg_start = Instant::now();
    let mut query_points = Vec::with_capacity(ZONE_TARGET);
    for (i, &cell) in disk.iter().take(ZONE_TARGET).enumerate() {
        index
            .register_zone(ZoneId(format!("synthetic-zone-{i:04}")), &[cell], None)
            .expect("distinct H3 cells should never conflict");
        let ll: LatLng = cell.into();
        query_points.push(GeoPoint {
            lat: ll.lat(),
            lng: ll.lng(),
        });
    }
    let reg_elapsed = reg_start.elapsed();

    assert_eq!(index.zone_count(), ZONE_TARGET);

    let lookup_start = Instant::now();
    let mut hit_count: usize = 0;
    for i in 0..LOOKUP_ITERATIONS {
        let pt = query_points[i % query_points.len()];
        let res = index
            .resolve_point(black_box(pt))
            .expect("synthetic lookup coordinates are valid");
        if !res.is_empty() {
            hit_count += 1;
        }
    }
    let lookup_elapsed = lookup_start.elapsed();

    assert_eq!(hit_count, LOOKUP_ITERATIONS);

    let lookups_per_sec = LOOKUP_ITERATIONS as f64 / lookup_elapsed.as_secs_f64();
    let ns_per_lookup = lookup_elapsed.as_nanos() as f64 / LOOKUP_ITERATIONS as f64;

    println!("=== H3 Resolution-9 Hexagonal Geofence Synthetic Benchmark ===");
    println!("Indexed zones         : {ZONE_TARGET}");
    println!(
        "Registration time     : {:.3} ms",
        reg_elapsed.as_secs_f64() * 1000.0
    );
    println!("Lookup iterations     : {LOOKUP_ITERATIONS} (100% hit verified)");
    println!(
        "Total lookup time     : {:.3} ms",
        lookup_elapsed.as_secs_f64() * 1000.0
    );
    println!("Mean lookup latency   : {ns_per_lookup:.1} ns/op");
    println!("Sustained throughput  : {lookups_per_sec:.0} lookups/sec");
}
