//! Where a server is declared to be: latitude and longitude in decimal degrees, and a name for people ("San Francisco"). The owner
//! gives it at `azproxy install --location LAT,LON --label TEXT`; the network picture (`azproxy status --network`) ranks the servers of a
//! network by the great-circle distance between these places, so that no table of addresses is needed.
//!
//! The degrees are kept as whole millionths of a degree (a place is known to about 11 centimetres), read without a floating point
//! number, so that the same text is the same place on every computer. Only the distance is a floating point value, and it is shown in whole
//! kilometres.

use azdrive_cli::tools::exit::Failure;

use crate::strict::Lines;

/// The first line of the file of a place.
pub const PLACE_HEADER: &str = "azproxy-place 1";
/// The most characters of a label.
pub const LABEL_MAX: usize = 64;
/// The most digits after the point that a place is given with (millionths of a degree).
pub const DECIMALS_MAX: usize = 6;

const MILLION: i64 = 1_000_000;
/// The mean radius of the earth in kilometres.
const EARTH_KM: f64 = 6371.0088;

/// A place: millionths of a degree north and east, and a label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    /// Latitude in millionths of a degree, from -90000000 to 90000000.
    pub lat: i32,
    /// Longitude in millionths of a degree, from -180000000 to 180000000.
    pub lon: i32,
    pub label: Option<String>,
}

/// One angle from its text: an optional sign, one to three digits, and up to [`DECIMALS_MAX`] digits after a point.
fn degrees(text: &str, what: &str, most: i64) -> Result<i32, Failure> {
    let bad = |why: &str| Failure::usage(format!("--location: the {what} {text:?} {why}. A place is LAT,LON in decimal degrees, for example 37.77,-122.42 (the latitude is from -90 to 90, the longitude from -180 to 180)"));
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, fraction) = digits.split_once('.').map_or((digits, ""), |(whole, fraction)| (whole, fraction));
    if whole.is_empty() || whole.len() > 3 || !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(bad("is not a number of degrees"));
    }
    if digits.contains('.') && (fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit())) {
        return Err(bad("is not a number of degrees"));
    }
    if fraction.len() > DECIMALS_MAX {
        return Err(bad(&format!("has more than {DECIMALS_MAX} digits after the point (that is finer than 11 centimetres)")));
    }
    let whole: i64 = whole.parse().map_err(|_| bad("is not a number of degrees"))?;
    let mut millionths: i64 = if fraction.is_empty() { 0 } else { fraction.parse().map_err(|_| bad("is not a number of degrees"))? };
    for _ in fraction.len()..DECIMALS_MAX {
        millionths *= 10;
    }
    let value = whole * MILLION + millionths;
    if value > most * MILLION {
        return Err(bad(&format!("is out of range: the {what} is from -{most} to {most}")));
    }
    i32::try_from(if negative { -value } else { value }).map_err(|_| bad("is out of range"))
}

/// Degrees as text from millionths: no zeros at the end, no point for a whole number.
fn degrees_text(value: i32) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let magnitude = i64::from(value).abs();
    let (whole, fraction) = (magnitude / MILLION, magnitude % MILLION);
    if fraction == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{fraction:06}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

impl Position {
    /// A place from `LAT,LON` and an optional label.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a text that is not two numbers of degrees in range, with the range named; a label that is empty, has
    /// a control character or is longer than [`LABEL_MAX`] characters.
    pub fn parse(location: &str, label: Option<&str>) -> Result<Position, Failure> {
        let Some((lat, lon)) = location.split_once(',') else {
            return Err(Failure::usage(format!("--location: {location:?} is not LAT,LON. A place is two numbers in decimal degrees with a comma between them, for example 37.77,-122.42")));
        };
        let lat = degrees(lat.trim(), "latitude", 90)?;
        let lon = degrees(lon.trim(), "longitude", 180)?;
        let label = label.map(Position::checked_label).transpose()?;
        Ok(Position { lat, lon, label })
    }

    /// A label as it is kept: at least one character, no control character, at most [`LABEL_MAX`] characters.
    ///
    /// # Errors
    ///
    /// A usage failure (64) naming what is wrong.
    pub fn checked_label(text: &str) -> Result<String, Failure> {
        let label = text.trim();
        if label.is_empty() {
            return Err(Failure::usage("--label: give a name, for example --label \"San Francisco\""));
        }
        if label.chars().any(char::is_control) {
            return Err(Failure::usage("--label: a name is one line of text"));
        }
        if label.chars().count() > LABEL_MAX {
            return Err(Failure::usage(format!("--label: a name has at most {LABEL_MAX} characters")));
        }
        Ok(label.to_string())
    }

    /// `LAT,LON` in decimal degrees, as `--location` takes it.
    #[must_use]
    pub fn coordinates(&self) -> String {
        format!("{},{}", degrees_text(self.lat), degrees_text(self.lon))
    }

    /// The words of a line: `San Francisco (37.77,-122.42)`, or the coordinates when there is no label.
    #[must_use]
    pub fn words(&self) -> String {
        match &self.label {
            Some(label) => format!("{label} ({})", self.coordinates()),
            None => self.coordinates(),
        }
    }

    /// The great-circle distance to `other` in whole kilometres (the haversine formula on a sphere of the mean radius of the earth).
    #[must_use]
    pub fn distance_km(&self, other: &Position) -> u32 {
        let to_radians = |millionths: i32| f64::from(millionths) / 1e6_f64 * std::f64::consts::PI / 180.0;
        let (lat_a, lat_b) = (to_radians(self.lat), to_radians(other.lat));
        let delta_lat = lat_b - lat_a;
        let delta_lon = to_radians(other.lon) - to_radians(self.lon);
        let half = (delta_lat / 2.0).sin().powi(2) + lat_a.cos() * lat_b.cos() * (delta_lon / 2.0).sin().powi(2);
        let angle = 2.0 * half.sqrt().min(1.0).asin();
        (EARTH_KM * angle).round() as u32
    }

    /// The text of the file of a place.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{PLACE_HEADER}\nlocation {}\n", self.coordinates());
        if let Some(label) = &self.label {
            text.push_str(&format!("label {label}\n"));
        }
        text
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not exactly this shape.
    pub fn from_text(text: &str) -> Result<Position, Failure> {
        let mut lines = Lines::new("a place", text, PLACE_HEADER)?;
        let location = lines.line("location")?;
        let label = lines.optional("label")?;
        lines.end()?;
        Position::parse(location, label).map_err(|failure| Failure::config("place-bad", format!("a place file is damaged: {}", failure.message)))
    }
}

#[cfg(test)]
#[path = "position_test.rs"]
mod tests;
