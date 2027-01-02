//! Weather fetching from Open-Meteo.
//!
//! Runs a background thread that:
//! 1. Geocodes `user.toml [weather] city` → latitude / longitude (once).
//! 2. Fetches current weather every hour and stores it in a shared `WeatherHandle`.
//!
//! The speech engine reads `WeatherHandle` each tick; if the cache is empty
//! (fetch never succeeded) weather triggers are suppressed.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

// ---- Public types ----

/// Simplified weather category matching `speech.toml` trigger values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeatherCategory {
    Sunny,
    Cloudy,
    Rainy,
    Snowy,
}

impl WeatherCategory {
    /// Maps a WMO weather code to a category.
    pub fn from_wmo(code: u16) -> Option<Self> {
        match code {
            0..=1             => Some(Self::Sunny),
            2..=3             => Some(Self::Cloudy),
            51..=67 | 80..=82 => Some(Self::Rainy),
            71..=77           => Some(Self::Snowy),
            _                 => None,
        }
    }

    /// String key as used in `speech.toml` `weather = ["sunny", ...]`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sunny  => "sunny",
            Self::Cloudy => "cloudy",
            Self::Rainy  => "rainy",
            Self::Snowy  => "snowy",
        }
    }
}

/// Current weather snapshot stored in the shared handle.
#[derive(Clone, Debug)]
pub struct WeatherInfo {
    pub category: WeatherCategory,
    pub temp_c: f64,
}

/// Geocoding resolution status exposed via [`WeatherHandle::geo_status`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeoStatus {
    /// Geocoding request is in flight.
    Resolving,
    /// Coordinates were successfully resolved (or supplied directly).
    Ok,
    /// The city name returned no matching results.
    NotFound,
    /// A network or parse error occurred during geocoding.
    Unavailable,
}

/// Combined internal state of the weather handle.
struct WeatherState {
    weather: Option<WeatherInfo>,
    geo: GeoStatus,
}

/// Only the event loop owns the sender. Replacing this handle wakes a
/// sleeping worker, and a late HTTP response has no route to the new cache.
pub struct WeatherHandle(Arc<Mutex<WeatherState>>, Option<mpsc::Sender<()>>);

impl WeatherHandle {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(WeatherState {
            weather: None,
            geo: GeoStatus::Resolving,
        })), None)
    }

    /// Returns the latest weather, or `None` if not yet fetched.
    pub fn get(&self) -> Option<WeatherInfo> {
        self.0.lock().ok()?.weather.clone()
    }

    /// Returns the current geocoding resolution status.
    pub fn geo_status(&self) -> GeoStatus {
        self.0.lock().ok()
            .map(|g| g.geo.clone())
            .unwrap_or(GeoStatus::Unavailable)
    }

    fn set_weather(&self, info: WeatherInfo) {
        if let Ok(mut guard) = self.0.lock() {
            guard.weather = Some(info);
        }
    }

    fn set_geo(&self, status: GeoStatus) {
        if let Ok(mut guard) = self.0.lock() {
            guard.geo = status;
        }
    }
}

// ---- Background thread ----

/// Spawn the weather background thread and return the shared handle.
///
/// If `cfg.enabled` is `false`, or if no location can be resolved, the handle
/// will have `geo_status() == GeoStatus::Unavailable` and `get()` returns `None`
/// forever (weather triggers are silently suppressed).
pub fn spawn(cfg: &crate::user_config::WeatherConfig) -> WeatherHandle {
    spawn_with(cfg, geocode_detailed, fetch_weather)
}

fn spawn_with(
    cfg: &crate::user_config::WeatherConfig,
    lookup: impl FnOnce(&str) -> GeoResult + Send + 'static,
    fetch: impl Fn(f64, f64) -> Result<WeatherInfo, Box<dyn std::error::Error>> + Send + 'static,
) -> WeatherHandle {
    let mut handle = WeatherHandle::new();

    if !cfg.enabled {
        handle.set_geo(GeoStatus::Unavailable);
        return handle;
    }

    // If lat/lon are supplied directly (and valid), mark geo as resolved
    // immediately so the status menu can show "✓" without waiting for the
    // background thread.
    let direct_coords = match (cfg.latitude, cfg.longitude) {
        (Some(lat), Some(lon)) if valid_coords(lat, lon) => Some((lat, lon)),
        (Some(_), Some(_)) => {
            eprintln!("[weather] Ignoring out-of-range coordinates");
            None
        }
        _ => None,
    };
    if direct_coords.is_some() {
        handle.set_geo(GeoStatus::Ok);
    }

    let city = cfg.city.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    if direct_coords.is_none() && city.is_none() {
        handle.set_geo(GeoStatus::Unavailable);
        return handle;
    }
    let (stop, cancel) = mpsc::channel();
    let worker = WeatherHandle(handle.0.clone(), None);
    let started = std::thread::Builder::new()
        .name("weather-fetch".into())
        .spawn(move || {
            let (lat, lon) = match direct_coords {
                Some(coords) => coords,
                None => match lookup(city.as_deref().unwrap()) {
                    GeoResult::Ok(lat, lon) => {
                        worker.set_geo(GeoStatus::Ok);
                        (lat, lon)
                    }
                    GeoResult::NotFound => return worker.set_geo(GeoStatus::NotFound),
                    GeoResult::Unavailable => return worker.set_geo(GeoStatus::Unavailable),
                },
            };
            const INTERVAL: Duration = Duration::from_secs(3600);
            while matches!(cancel.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                let start = Instant::now();
                match fetch(lat,lon) {
                    Ok(info) => worker.set_weather(info),
                    Err(_) => eprintln!("[weather] Fetch failed"),
                }
                if !matches!(cancel.recv_timeout(INTERVAL.saturating_sub(start.elapsed())),
                    Err(mpsc::RecvTimeoutError::Timeout)) { break; }
            }
        });
    if started.is_ok() {
        handle.1 = Some(stop);
    } else {
        handle.set_geo(GeoStatus::Unavailable);
        eprintln!("[weather] Could not start weather worker");
    }
    handle
}

// ---- Geocoding ----

/// Detailed geocoding result distinguishing failure modes.
enum GeoResult {
    Ok(f64, f64),
    NotFound,
    Unavailable,
}

/// Build an HTTP agent with bounded timeouts restricted to HTTPS.
///
/// Without an explicit timeout a stalled connection would pin the weather
/// thread indefinitely; `https_only` prevents accidental plaintext requests
/// if a future endpoint URL is ever misconfigured.
fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

/// Returns `true` if the coordinate pair is within valid Earth bounds.
fn valid_coords(lat: f64, lon: f64) -> bool {
    lat.is_finite() && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
}

fn geocode_detailed(city: &str) -> GeoResult {
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=en&format=json",
        urlencoded(city)
    );
    let body: serde_json::Value = match http_agent().get(&url).call() {
        Ok(mut resp) => match resp.body_mut().read_json() {
            Ok(v)  => v,
            Err(_) => return GeoResult::Unavailable,
        },
        Err(_) => return GeoResult::Unavailable,
    };
    let results = match body.get("results").and_then(|r| r.as_array()) {
        Some(r) if !r.is_empty() => r,
        _ => return GeoResult::NotFound,
    };
    let result = &results[0];
    let lat = match result.get("latitude").and_then(|v| v.as_f64()) {
        Some(v) => v,
        None    => return GeoResult::Unavailable,
    };
    let lon = match result.get("longitude").and_then(|v| v.as_f64()) {
        Some(v) => v,
        None    => return GeoResult::Unavailable,
    };
    if !valid_coords(lat, lon) {
        return GeoResult::Unavailable;
    }
    GeoResult::Ok(lat, lon)
}

// ---- Weather fetch ----

fn fetch_weather(lat: f64, lon: f64) -> Result<WeatherInfo, Box<dyn std::error::Error>> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast\
         ?latitude={lat:.4}&longitude={lon:.4}\
         &current=weather_code,temperature_2m\
         &forecast_days=1"
    );
    let body: serde_json::Value = http_agent()
        .get(&url)
        .call()?
        .body_mut()
        .read_json()?;
    let current = body.get("current")
        .ok_or("missing 'current'")?;
    let code = current.get("weather_code")
        .and_then(|v| v.as_u64())
        .ok_or("missing weather_code")? as u16;
    let temp_c = current.get("temperature_2m")
        .and_then(|v| v.as_f64())
        .ok_or("missing temperature_2m")?;
    let category = WeatherCategory::from_wmo(code)
        .ok_or_else(|| format!("unknown WMO code {code}"))?;
    Ok(WeatherInfo { category, temp_c })
}

// ---- Utility ----

/// Percent-encode a plain ASCII city name for URL use.
fn urlencoded(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' {
                vec![c]
            } else if c == ' ' {
                vec!['+']
            } else {
                // Percent-encode non-ASCII / special chars (basic, covers city names).
                let mut buf = [0u8; 4];
                let bytes = c.encode_utf8(&mut buf).as_bytes().to_owned();
                bytes.iter()
                    .flat_map(|b| {
                        let hi = char::from_digit((b >> 4) as u32, 16).unwrap().to_ascii_uppercase();
                        let lo = char::from_digit((b & 0xf) as u32, 16).unwrap().to_ascii_uppercase();
                        vec!['%', hi, lo]
                    })
                    .collect::<Vec<char>>()
            }
        })
        .collect()
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::user_config::WeatherConfig;

    fn wait(mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
    }

    #[test]
    fn cancelled_lookup_does_not_fetch_or_publish_in_the_replacement() {
        let (ready,started)=mpsc::channel();
        let (resume,gate)=mpsc::channel();
        let city=WeatherConfig { city:Some("old".into()), ..Default::default() };
        let old=spawn_with(&city,move |_|{
            ready.send(()).unwrap();
            gate.recv().unwrap();
            GeoResult::Ok(0.,0.)
        },|_,_| panic!("Stale coordinates"));
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        let weak=Arc::downgrade(&old.0);
        drop(old);
        let next=spawn_with(&city,|_| GeoResult::NotFound, |_,_|unreachable!());
        resume.send(()).unwrap();
        wait(|| weak.upgrade().is_none() && next.geo_status()==GeoStatus::NotFound);
        assert!(next.get().is_none());
        let disabled=spawn(&WeatherConfig{enabled:false,..city});
        assert!(disabled.1.is_none());
    }

    #[test]
    fn manual_coordinates_skip_lookup_and_replacing_the_handle_wakes_the_worker() {
        let empty=WeatherConfig { city:Some("  ".into()), ..Default::default() };
        assert!(spawn(&empty).1.is_none());
        let direct=WeatherConfig{latitude:Some(1.),longitude:Some(2.),..empty};
        let active=spawn_with(&direct, |_|unreachable!(), |x,y| {
            assert_eq!((x,y),(1.,2.));
            Ok(WeatherInfo{category:WeatherCategory::Sunny,temp_c:22.})
        });
        wait(||active.get().is_some());
        let weak=Arc::downgrade(&active.0);
        drop(active);
        wait(|| weak.upgrade().is_none());
    }
}
