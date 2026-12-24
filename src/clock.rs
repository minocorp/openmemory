use std::sync::OnceLock;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ZonedDateTime, civil::Date};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};

// The time zone of the owner, for a setting that only the settings file holds.
static ZONE: OnceLock<TimeZone> = OnceLock::new();

pub(crate) fn use_zone(name: &str) {
    if let Ok(zone) = TimeZone::get(name) {
        ZONE.get_or_init(|| zone);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Moment(Timestamp);

impl Moment {
    pub(crate) fn now() -> Self {
        Self::whole(Timestamp::now())
    }

    fn whole(at: Timestamp) -> Self {
        Self(Timestamp::from_second(at.as_second()).unwrap_or(at))
    }

    pub(crate) fn from_seconds(seconds: i64) -> Self {
        Self(Timestamp::from_second(seconds).unwrap_or_default())
    }

    pub(crate) fn date_and_time(self) -> String {
        self.local().strftime("%-d %B %Y at %H:%M").to_string()
    }

    // Fit for the name of a file.
    pub(crate) fn stamp(self) -> String {
        self.local().strftime("%Y%m%d-%H%M%S").to_string()
    }

    pub(crate) fn days_ago(days: i64) -> Self {
        Self::now().plus(SignedDuration::from_hours(-24 * days))
    }

    pub(crate) fn plus(self, span: SignedDuration) -> Self {
        Self(self.0.saturating_add(span).unwrap_or(self.0))
    }

    pub(crate) fn since(self, earlier: Self) -> SignedDuration {
        self.0.duration_since(earlier.0)
    }

    pub(crate) fn local(self) -> ZonedDateTime {
        self.0
            .to_zoned_datetime(ZONE.get().cloned().unwrap_or_else(TimeZone::system))
    }

    pub(crate) fn date(self) -> Date {
        self.local().date()
    }

    pub(crate) fn weekday(self) -> String {
        self.local().strftime("%A").to_string()
    }

    pub(crate) fn day_and_month(self) -> String {
        self.local().strftime("%-d %b").to_string()
    }

    pub(crate) fn month_and_year(self) -> String {
        self.local().strftime("%b %Y").to_string()
    }

    pub(crate) fn full_date(self) -> String {
        self.local().strftime("%-d %B %Y").to_string()
    }
}

pub(crate) fn today() -> Date {
    Moment::now().date()
}

impl std::str::FromStr for Moment {
    type Err = jiff::Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(Self)
    }
}

impl std::fmt::Display for Moment {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl ToSql for Moment {
    fn to_sql(&self, column: Assign) -> rusqlite::Result<()> {
        self.0.to_string().into_sql(column)
    }
}

impl FromSql for Moment {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map(Self)
            .map_err(|error| FromSqlError::Other(Box::new(error)))
    }
}
