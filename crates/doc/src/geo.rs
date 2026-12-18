//! A drawing's place on the Earth: one drawing point tied to a latitude and longitude (WGS 84),
//! the direction of north in the drawing and the length of a drawing unit, so that any drawing
//! point has a latitude and longitude and any latitude and longitude has a drawing point.
//!
//! The drawing is taken to lie in the plane of a Universal Transverse Mercator zone (WGS 84,
//! EPSG 32601–32660 north and 32701–32760 south): a drawing unit is `unit` metres of grid
//! distance and "north" is the zone's grid north. That is how survey and civil drawings are
//! usually drawn, and a drawing already drawn in UTM coordinates (in metres) maps one to one
//! when its location is set at a point with that point's own latitude and longitude.
//!
//! The projection is the Krüger series to fourth order in the third flattening (Karney,
//! "Transverse Mercator with an accuracy of a few nanometers", J. Geodesy 85, 2011, eqs. 35–36
//! and the series below them), accurate to well under a millimetre within a zone.

use cadcraft_geom::Vec2;
use serde::{Deserialize, Serialize};

/// WGS 84 semi-major axis, metres.
const A: f64 = 6_378_137.0;
/// WGS 84 flattening.
const F: f64 = 1.0 / 298.257_223_563;
/// UTM scale on the central meridian.
const K0: f64 = 0.9996;
/// UTM false easting, metres.
const FALSE_EASTING: f64 = 500_000.0;
/// UTM false northing of the southern zones, metres.
const FALSE_NORTHING_SOUTH: f64 = 10_000_000.0;
/// The UTM grid covers latitudes up to these (the polar regions use another grid).
pub const MAX_LATITUDE: f64 = 84.0;
pub const MIN_LATITUDE: f64 = -80.0;

/// Why a location can't be set.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GeoError {
    #[error("latitude must be between {MIN_LATITUDE} and {MAX_LATITUDE} degrees (the UTM grid's range)")]
    Latitude,
    #[error("longitude must be between -180 and 180 degrees")]
    Longitude,
    #[error("UTM zone must be 1 to 60")]
    Zone,
    #[error("the length of a drawing unit must be a positive number of metres")]
    Unit,
    #[error("values must be finite numbers")]
    NotFinite,
}

/// A drawing's geographic location ([module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoLocation {
    /// Latitude of the reference point, degrees north (WGS 84).
    pub latitude: f64,
    /// Longitude of the reference point, degrees east (WGS 84).
    pub longitude: f64,
    /// Height of the reference point, metres. Kept and reported; it does not change positions.
    #[serde(default)]
    pub elevation: f64,
    /// The drawing point at the reference latitude and longitude.
    pub point: Vec2,
    /// The direction of north in the drawing: degrees counterclockwise from the drawing's +Y axis.
    #[serde(default)]
    pub north: f64,
    /// Metres per drawing unit.
    pub unit: f64,
    /// UTM zone, 1–60.
    pub zone: u8,
    /// The zone's southern-hemisphere grid (false northing 10,000 km).
    #[serde(default)]
    pub south: bool,
}

impl GeoLocation {
    /// A location with `latitude`/`longitude` (degrees) at drawing point `point`; north is
    /// `north` degrees counterclockwise from +Y, one drawing unit is `unit` metres. The zone is
    /// `zone` or the standard one for `longitude`; the hemisphere is `latitude`'s.
    pub fn new(latitude: f64, longitude: f64, point: Vec2, north: f64, unit: f64, zone: Option<u8>) -> Result<Self, GeoError> {
        if ![latitude, longitude, point.x, point.y, north, unit].iter().all(|v| v.is_finite()) {
            return Err(GeoError::NotFinite);
        }
        if !(MIN_LATITUDE..=MAX_LATITUDE).contains(&latitude) {
            return Err(GeoError::Latitude);
        }
        if !(-180.0..=180.0).contains(&longitude) {
            return Err(GeoError::Longitude);
        }
        if unit <= 0.0 {
            return Err(GeoError::Unit);
        }
        let zone = match zone {
            Some(z) if (1..=60).contains(&z) => z,
            Some(_) => return Err(GeoError::Zone),
            None => zone_of(longitude),
        };
        Ok(GeoLocation { latitude, longitude, elevation: 0.0, point, north: north.rem_euclid(360.0), unit, zone, south: latitude < 0.0 })
    }

    /// Whether every value is usable (a location read from a file is checked with this).
    pub fn is_valid(&self) -> bool {
        GeoLocation::new(self.latitude, self.longitude, self.point, self.north, self.unit, Some(self.zone)).is_ok() && self.elevation.is_finite()
    }

    /// The EPSG code of the location's grid (WGS 84 / UTM zone).
    pub fn epsg(&self) -> u32 {
        (if self.south { 32700 } else { 32600 }) + u32::from(self.zone)
    }

    /// The grid's name, e.g. `WGS 84 / UTM zone 47N`.
    pub fn grid_name(&self) -> String {
        format!("WGS 84 / UTM zone {}{}", self.zone, if self.south { 'S' } else { 'N' })
    }

    fn central_meridian(&self) -> f64 {
        f64::from(self.zone) * 6.0 - 183.0
    }

    fn false_northing(&self) -> f64 {
        if self.south { FALSE_NORTHING_SOUTH } else { 0.0 }
    }

    /// Unit vectors of grid east and grid north in the drawing.
    fn axes(&self) -> (Vec2, Vec2) {
        let (s, c) = self.north.to_radians().sin_cos();
        (Vec2::new(c, s), Vec2::new(-s, c))
    }

    /// The reference point's grid easting and northing, metres.
    fn reference_grid(&self) -> (f64, f64) {
        forward(self.latitude, self.longitude, self.central_meridian(), self.false_northing())
    }

    /// Grid easting and northing (metres, in the location's zone) of drawing point `p`.
    pub fn grid_of(&self, p: Vec2) -> (f64, f64) {
        let (e0, n0) = self.reference_grid();
        let (east, north) = self.axes();
        let d = (p - self.point) * self.unit;
        (e0 + d.dot(east), n0 + d.dot(north))
    }

    /// The drawing point at grid easting `e` and northing `n` (metres, in the location's zone).
    pub fn point_of_grid(&self, e: f64, n: f64) -> Vec2 {
        let (e0, n0) = self.reference_grid();
        let (east, north) = self.axes();
        self.point + (east * (e - e0) + north * (n - n0)) * (1.0 / self.unit)
    }

    /// Latitude and longitude (degrees) of drawing point `p`; `None` when it isn't finite.
    pub fn latlon_of(&self, p: Vec2) -> Option<(f64, f64)> {
        let (e, n) = self.grid_of(p);
        let (lat, lon) = inverse(e, n, self.central_meridian(), self.false_northing());
        (lat.is_finite() && lon.is_finite()).then(|| (lat, wrap_longitude(lon)))
    }

    /// The drawing point at `latitude`/`longitude` (degrees); `None` outside the ranges the grid
    /// covers.
    pub fn point_of_latlon(&self, latitude: f64, longitude: f64) -> Option<Vec2> {
        if !latitude.is_finite() || !longitude.is_finite() || !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
            return None;
        }
        let (e, n) = forward(latitude, longitude, self.central_meridian(), self.false_northing());
        let p = self.point_of_grid(e, n);
        p.is_finite().then_some(p)
    }
}

/// The standard UTM zone of `longitude` (degrees): 6° bands from 180° W, 180° E in zone 60.
pub fn zone_of(longitude: f64) -> u8 {
    let z = ((longitude + 180.0) / 6.0).floor() as i64 + 1;
    z.clamp(1, 60) as u8
}

fn wrap_longitude(lon: f64) -> f64 {
    let w = (lon + 180.0).rem_euclid(360.0) - 180.0;
    if w == -180.0 && lon > 0.0 { 180.0 } else { w }
}

/// The series' constants: third flattening, rectifying radius × k0, α (forward), β and δ (inverse).
struct Series {
    n: f64,
    ka: f64,
    alpha: [f64; 4],
    beta: [f64; 4],
    delta: [f64; 4],
}

fn series() -> Series {
    let n = F / (2.0 - F);
    let (n2, n3, n4) = (n * n, n * n * n, n * n * n * n);
    let rect = A / (1.0 + n) * (1.0 + n2 / 4.0 + n4 / 64.0);
    Series {
        n,
        ka: K0 * rect,
        alpha: [
            n / 2.0 - 2.0 / 3.0 * n2 + 5.0 / 16.0 * n3 + 41.0 / 180.0 * n4,
            13.0 / 48.0 * n2 - 3.0 / 5.0 * n3 + 557.0 / 1440.0 * n4,
            61.0 / 240.0 * n3 - 103.0 / 140.0 * n4,
            49561.0 / 161_280.0 * n4,
        ],
        beta: [
            n / 2.0 - 2.0 / 3.0 * n2 + 37.0 / 96.0 * n3 - 1.0 / 360.0 * n4,
            1.0 / 48.0 * n2 + 1.0 / 15.0 * n3 - 437.0 / 1440.0 * n4,
            17.0 / 480.0 * n3 - 37.0 / 840.0 * n4,
            4397.0 / 161_280.0 * n4,
        ],
        delta: [
            2.0 * n - 2.0 / 3.0 * n2 - 2.0 * n3 + 116.0 / 45.0 * n4,
            7.0 / 3.0 * n2 - 8.0 / 5.0 * n3 - 227.0 / 45.0 * n4,
            56.0 / 15.0 * n3 - 136.0 / 35.0 * n4,
            4279.0 / 630.0 * n4,
        ],
    }
}

/// Latitude/longitude (degrees) to transverse Mercator easting/northing (metres).
fn forward(lat: f64, lon: f64, lon0: f64, false_northing: f64) -> (f64, f64) {
    let s = series();
    let phi = lat.to_radians();
    let dl = (lon - lon0).to_radians();
    let e2n = 2.0 * s.n.sqrt() / (1.0 + s.n);
    let t = (phi.sin().atanh() - e2n * (e2n * phi.sin()).atanh()).sinh();
    let xi = t.atan2(dl.cos());
    let eta = (dl.sin() / (1.0 + t * t).sqrt()).atanh();
    let (mut x, mut y) = (eta, xi);
    for (j, a) in s.alpha.iter().enumerate() {
        let k = 2.0 * (j as f64 + 1.0);
        x += a * (k * xi).cos() * (k * eta).sinh();
        y += a * (k * xi).sin() * (k * eta).cosh();
    }
    (FALSE_EASTING + s.ka * x, false_northing + s.ka * y)
}

/// Transverse Mercator easting/northing (metres) to latitude/longitude (degrees).
fn inverse(e: f64, n: f64, lon0: f64, false_northing: f64) -> (f64, f64) {
    let s = series();
    let xi = (n - false_northing) / s.ka;
    let eta = (e - FALSE_EASTING) / s.ka;
    let (mut xp, mut ep) = (xi, eta);
    for (j, b) in s.beta.iter().enumerate() {
        let k = 2.0 * (j as f64 + 1.0);
        xp -= b * (k * xi).sin() * (k * eta).cosh();
        ep -= b * (k * xi).cos() * (k * eta).sinh();
    }
    let chi = (xp.sin() / ep.cosh()).asin();
    let mut phi = chi;
    for (j, d) in s.delta.iter().enumerate() {
        phi += d * (2.0 * (j as f64 + 1.0) * chi).sin();
    }
    let lon = lon0 + ep.sinh().atan2(xp.cos()).to_degrees();
    (phi.to_degrees(), lon)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    // Grid coordinates from an independent implementation (PROJ 9, EPSG 4326 to 32647 and
    // 32756): the projection is checked against outside values, not against itself.
    #[test]
    fn known_places_land_on_their_grid_coordinates_from_proj() {
        let (e, n) = forward(13.75, 100.5, 99.0, 0.0);
        assert!(close(e, 662_176.290, 0.005) && close(n, 1_520_582.494, 0.005), "{e} {n}");
        let (e, n) = forward(-33.86, 151.21, 153.0, FALSE_NORTHING_SOUTH);
        assert!(close(e, 334_416.394, 0.005) && close(n, 6_251_925.360, 0.005), "{e} {n}");
    }

    #[test]
    fn drawing_points_round_trip_through_latitude_and_longitude() {
        let g = GeoLocation::new(-33.86, 151.21, Vec2::new(250.0, -40.0), 30.0, 0.001, None).unwrap();
        assert!(g.south);
        for p in [Vec2::new(250.0, -40.0), Vec2::new(1.0e6, 3.0e5), Vec2::new(-2.0e6, -7.5e5)] {
            let (lat, lon) = g.latlon_of(p).unwrap();
            let back = g.point_of_latlon(lat, lon).unwrap();
            // Within a millimetre (a drawing unit here is a millimetre).
            assert!(back.near(p, 1.0), "{p:?} -> {back:?}");
        }
    }

    #[test]
    fn the_reference_point_is_at_the_reference_latitude_and_longitude() {
        let g = GeoLocation::new(13.7563, 100.5018, Vec2::new(10.0, 20.0), 0.0, 1.0, None).unwrap();
        let (lat, lon) = g.latlon_of(Vec2::new(10.0, 20.0)).unwrap();
        assert!(close(lat, 13.7563, 1e-9) && close(lon, 100.5018, 1e-9), "{lat} {lon}");
    }

    #[test]
    fn north_turns_with_the_north_direction() {
        // North 90° counterclockwise from +Y points along -X: moving along -X goes north.
        let g = GeoLocation::new(13.0, 100.0, Vec2::ZERO, 90.0, 1.0, None).unwrap();
        let (lat0, lon0) = g.latlon_of(Vec2::ZERO).unwrap();
        let (lat1, lon1) = g.latlon_of(Vec2::new(-1000.0, 0.0)).unwrap();
        assert!(lat1 > lat0 && close(lon1, lon0, 1e-4));
    }

    #[test]
    fn out_of_range_values_are_refused() {
        assert_eq!(GeoLocation::new(89.0, 0.0, Vec2::ZERO, 0.0, 1.0, None), Err(GeoError::Latitude));
        assert_eq!(GeoLocation::new(0.0, 190.0, Vec2::ZERO, 0.0, 1.0, None), Err(GeoError::Longitude));
        assert_eq!(GeoLocation::new(0.0, 0.0, Vec2::ZERO, 0.0, 0.0, None), Err(GeoError::Unit));
        assert_eq!(GeoLocation::new(0.0, 0.0, Vec2::ZERO, 0.0, 1.0, Some(61)), Err(GeoError::Zone));
    }
}
