# H3 Hexagonal Geofence & Conflict Guard Benchmark

[![CI](https://github.com/DanRows/h3-hexagonal-geofence-bench/actions/workflows/ci.yml/badge.svg)](https://github.com/DanRows/h3-hexagonal-geofence-bench/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A clean-room Rust crate demonstrating **Hexagonal Architecture (*Ports & Adapters*)** for parcel-scale geospatial indexing over Uber's **H3** grid (Resolution 9) and lock-free concurrent maps (`DashMap`), including **2D + vertical-envelope (multi-floor) conflict detection** and a **synthetic lookup-latency benchmark**.

> **Clean-Room Notice:** This repository abstracts architectural patterns from **−OH Oxydryl** (the spatial compliance engine inside **Fission Engine**). No proprietary schemas, fraud scoring rules, or production endpoints are included.

---

## Hexagonal Architecture

```mermaid
flowchart LR
    CALLER["Application / Telemetry Caller"] --> PORT["SpatialIndex Port (Trait)\nregister_zone · resolve_point · remove_zone"]
    PORT --> ADAPTER["H3DashMapIndex Adapter\nRes-9 Cell Hashing · Reverse Cell Map"]
    ADAPTER --> GUARD["Overlap Conflict Guard\n2D Cell + VerticalRange Floor Interval"]
    ADAPTER --> STORE["Lock-Free DashMap Buckets\nO(1)-Amortized Coordinate Lookup"]
```

---

## Key Engineering Properties

1. **Deterministic Parcel-Scale Indexing (`Resolution::Nine`):** Converts WGS84 coordinates to H3 Resolution 9 cells (~0.1 km² hexagons) without heavy R-tree rebalancing overhead during concurrent writes.
2. **2D + Vertical Envelope Conflict Guard:** Rejects overlapping registrations on the same H3 cell (`SpatialError::OverlapConflict`), while permitting disjoint vertical floor intervals (`VerticalRange`) within the same physical footprint (e.g., multi-story urban units).
3. **Pre-Flight Atomicity & Clean Eviction:** Validates all cells prior to mutating state and cleanly prunes empty reverse-index buckets on `remove_zone`.
4. **Lock-Free Read Concurrency:** Built on `DashMap` so coordinate lookups avoid global `RwLock` write-starvation under mixed telemetry/origination workloads.

---

## Run Tests & Synthetic Benchmark

```bash
# Run unit tests (conflict guards, vertical slices, eviction)
cargo test

# Run release-mode synthetic benchmark (1,000 Res-9 zones, 50,000 lookups)
cargo run --release --bin bench_synthetic
```

---

## License

MIT — see [`LICENSE`](LICENSE).
