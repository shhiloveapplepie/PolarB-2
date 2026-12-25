//! Local-only listening statistics computed from the play history.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use crate::model::PlayEvent;
use crate::util::{civil_from_days, weekday_from_days, weekday_short};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TopTrack {
    pub track_key: String,
    pub title: String,
    pub artist: String,
    pub thumbnail: Option<String>,
    pub plays: u64,
    pub secs: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TopArtist {
    pub name: String,
    pub plays: u64,
    pub secs: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct DayCount {
    /// Days since 1970-01-01 in local time.
    pub day: i64,
    /// Short chart label, e.g. `Fri 25`.
    pub label: String,
    pub plays: u64,
    pub secs: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StatsSummary {
    pub total_plays: u64,
    pub total_secs: u64,
    pub unique_tracks: u64,
    pub unique_artists: u64,
    pub first_ts: u64,
    pub last_ts: u64,
    pub top_tracks: Vec<TopTrack>,
    pub top_artists: Vec<TopArtist>,
    /// The last N days, ascending, including quiet days as zeroes.
    pub daily: Vec<DayCount>,
    /// Plays per local hour, index 0 = 00:00–00:59.
    pub hourly: [u64; 24],
    /// Plays per weekday, index 0 = Sunday.
    pub weekdays: [u64; 7],
    pub streak_days: u32,
    pub active_days: u32,
    pub best_day: Option<DayCount>,
}

pub fn local_day(ts: u64, tz_offset_secs: i64) -> i64 {
    (ts as i64 + tz_offset_secs).div_euclid(86_400)
}

pub fn local_hour(ts: u64, tz_offset_secs: i64) -> usize {
    ((ts as i64 + tz_offset_secs).rem_euclid(86_400) / 3600) as usize
}

fn day_label(day: i64) -> String {
    let (_, _, day_of_month) = civil_from_days(day);
    let weekday = weekday_from_days(day);
    format!("{} {day_of_month}", weekday_short(weekday))
}

struct TrackAgg {
    title: String,
    artist: String,
    thumbnail: Option<String>,
    plays: u64,
    secs: u64,
    last_ts: u64,
}

/// Compute everything the Stats screen shows from the raw play history.
/// `daily_days` is the number of local days to include (clamped to 1..=90).
pub fn compute_stats(events: &[PlayEvent], tz_offset_secs: i64, now: u64, daily_days: usize) -> StatsSummary {
    let mut summary = StatsSummary::default();
    if events.is_empty() {
        let daily_days = daily_days.clamp(1, 90);
        let today = local_day(now, tz_offset_secs);
        summary.daily = (0..daily_days as i64)
            .rev()
            .map(|offset| {
                let day = today - offset;
                DayCount {
                    day,
                    label: day_label(day),
                    plays: 0,
                    secs: 0,
                }
            })
            .collect();
        return summary;
    }

    let daily_days = daily_days.clamp(1, 90);
    let today = local_day(now, tz_offset_secs);
    let window_start = today - daily_days as i64 + 1;

    let mut tracks: HashMap<String, TrackAgg> = HashMap::new();
    let mut artists: HashMap<String, (u64, u64)> = HashMap::new();
    let mut days: HashMap<i64, (u64, u64)> = HashMap::new();
    let mut day_plays: HashSet<i64> = HashSet::new();
    let mut first_ts = u64::MAX;
    let mut last_ts = 0u64;

    for event in events {
        let listened = event.listened_secs as u64;
        summary.total_plays += 1;
        summary.total_secs += listened;
        first_ts = first_ts.min(event.ts);
        last_ts = last_ts.max(event.ts);

        let entry = tracks.entry(event.track_key.clone()).or_insert_with(|| TrackAgg {
            title: event.title.clone(),
            artist: event.artist.clone(),
            thumbnail: event.thumbnail.clone(),
            plays: 0,
            secs: 0,
            last_ts: 0,
        });
        entry.plays += 1;
        entry.secs += listened;
        if event.ts >= entry.last_ts {
            entry.last_ts = event.ts;
            entry.title = event.title.clone();
            entry.artist = event.artist.clone();
            if event.thumbnail.is_some() {
                entry.thumbnail = event.thumbnail.clone();
            }
        }

        let artist_name = if event.artist.trim().is_empty() {
            "Unknown artist".to_string()
        } else {
            event.artist.trim().to_string()
        };
        let artist = artists.entry(artist_name).or_insert((0, 0));
        artist.0 += 1;
        artist.1 += listened;

        let day = local_day(event.ts, tz_offset_secs);
        let hour = local_hour(event.ts, tz_offset_secs);
        let weekday = weekday_from_days(day) as usize;
        summary.hourly[hour.min(23)] += 1;
        summary.weekdays[weekday.min(6)] += 1;

        let day_entry = days.entry(day).or_insert((0, 0));
        day_entry.0 += 1;
        day_entry.1 += listened;
        if (window_start..=today).contains(&day) {
            day_plays.insert(day);
        }
    }

    summary.first_ts = first_ts.min(last_ts);
    summary.last_ts = last_ts;
    summary.unique_tracks = tracks.len() as u64;
    summary.unique_artists = artists.len() as u64;
    summary.active_days = days.len() as u32;

    let mut top_tracks: Vec<TopTrack> = tracks
        .into_iter()
        .map(|(key, agg)| TopTrack {
            track_key: key,
            title: agg.title,
            artist: agg.artist,
            thumbnail: agg.thumbnail,
            plays: agg.plays,
            secs: agg.secs,
        })
        .collect();
    top_tracks.sort_by(|a, b| {
        b.plays
            .cmp(&a.plays)
            .then(b.secs.cmp(&a.secs))
            .then(a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    top_tracks.truncate(20);
    summary.top_tracks = top_tracks;

    let mut top_artists: Vec<TopArtist> = artists
        .into_iter()
        .map(|(name, (plays, secs))| TopArtist { name, plays, secs })
        .collect();
    top_artists.sort_by(|a, b| {
        b.plays
            .cmp(&a.plays)
            .then(b.secs.cmp(&a.secs))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    top_artists.truncate(20);
    summary.top_artists = top_artists;

    summary.daily = (window_start..=today)
        .map(|day| {
            let (plays, secs) = days.get(&day).copied().unwrap_or((0, 0));
            DayCount {
                day,
                label: day_label(day),
                plays,
                secs,
            }
        })
        .collect();

    summary.best_day = days
        .iter()
        .map(|(&day, &(plays, secs))| DayCount {
            day,
            label: day_label(day),
            plays,
            secs,
        })
        .max_by(|a, b| a.plays.cmp(&b.plays).then(a.secs.cmp(&b.secs)));

    // A streak stays alive if the user listened today or yesterday.
    let mut cursor = if days.contains_key(&today) {
        today
    } else if days.contains_key(&(today - 1)) {
        today - 1
    } else {
        today
    };
    let mut streak = 0u32;
    while days.contains_key(&cursor) {
        streak += 1;
        cursor -= 1;
    }
    summary.streak_days = streak;
    summary
}

/// Convenience for tests/UI: total listening time in the last 7 days.
pub fn secs_last_days(events: &[PlayEvent], tz_offset_secs: i64, now: u64, days: i64) -> u64 {
    let today = local_day(now, tz_offset_secs);
    let start = today - days.max(1) + 1;
    events
        .iter()
        .filter(|event| local_day(event.ts, tz_offset_secs) >= start)
        .map(|event| event.listened_secs as u64)
        .sum()
}

/// Rough "most active hour" helper used for the listening-clock caption.
pub fn peak_hour(summary: &StatsSummary) -> Option<usize> {
    let (hour, plays) = summary
        .hourly
        .iter()
        .enumerate()
        .max_by_key(|(hour, plays)| (**plays, std::cmp::Reverse(*hour)))?;
    if *plays == 0 {
        None
    } else {
        Some(hour)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PlayEvent, Source};
    use crate::util::days_from_civil;

    fn ts(day: i64, hour: u32) -> u64 {
        (day * 86_400 + hour as i64 * 3600) as u64
    }

    fn event(day: i64, hour: u32, key: &str, title: &str, artist: &str, listened: u32) -> PlayEvent {
        PlayEvent {
            ts: ts(day, hour),
            track_key: key.into(),
            title: title.into(),
            artist: artist.into(),
            album: None,
            thumbnail: None,
            source: Source::YouTube,
            duration: 240,
            listened_secs: listened,
        }
    }

    #[test]
    fn empty_history_still_builds_chart() {
        let now = ts(days_from_civil(2026, 12, 25), 12);
        let summary = compute_stats(&[], 0, now, 14);
        assert_eq!(summary.total_plays, 0);
        assert_eq!(summary.daily.len(), 14);
        assert_eq!(summary.daily.last().unwrap().label, "Fri 25");
        assert!(summary.streak_days == 0);
        assert!(summary.best_day.is_none());
    }

    #[test]
    fn totals_tops_and_streaks() {
        let today = days_from_civil(2026, 12, 25);
        let now = ts(today, 20);
        let events = vec![
            event(today, 9, "a", "Song A", "Artist A", 200),
            event(today, 10, "a", "Song A", "Artist A", 200),
            event(today, 23, "b", "Song B", "Artist B", 150),
            event(today - 1, 23, "b", "Song B", "Artist B", 150),
            event(today - 2, 8, "c", "Song C", "Artist A", 60),
            event(today - 5, 8, "c", "Song C", "Artist A", 60),
        ];
        let summary = compute_stats(&events, 0, now, 14);

        assert_eq!(summary.total_plays, 6);
        assert_eq!(summary.total_secs, 200 + 200 + 150 + 150 + 60 + 60);
        assert_eq!(summary.unique_tracks, 3);
        assert_eq!(summary.unique_artists, 2);
        assert_eq!(summary.active_days, 4);
        assert_eq!(summary.top_tracks[0].track_key, "a");
        assert_eq!(summary.top_tracks[0].plays, 2);
        assert_eq!(summary.top_tracks[0].secs, 400);
        assert_eq!(summary.top_tracks[1].track_key, "b");
        // Tie on plays (3 each), Artist A has more seconds.
        assert_eq!(summary.top_artists[0].name, "Artist A");
        assert_eq!(summary.daily.len(), 14);
        assert_eq!(summary.daily.last().unwrap().plays, 3);
        assert_eq!(summary.daily[summary.daily.len() - 2].plays, 1);
        assert_eq!(summary.hourly[9], 1);
        assert_eq!(summary.hourly[10], 1);
        assert_eq!(summary.hourly[23], 2);
        assert_eq!(summary.hourly[8], 2);
        assert_eq!(summary.weekdays[weekday_from_days(today) as usize], 3);
        assert_eq!(summary.streak_days, 3);
        let best = summary.best_day.clone().unwrap();
        assert_eq!(best.day, today);
        assert_eq!(best.plays, 3);
        assert_eq!(peak_hour(&summary), Some(8));
        assert_eq!(secs_last_days(&events, 0, now, 7), 820);
    }

    #[test]
    fn timezone_offsets_shift_days_and_hours() {
        let day = days_from_civil(2026, 12, 25);
        // 23:30 UTC on the 25th is 08:30 on the 26th in UTC+9.
        let events = vec![event(day, 23, "a", "Song", "Artist", 100)];
        let now = ts(day, 23) + 1800;
        let utc = compute_stats(&events, 0, now, 3);
        assert_eq!(utc.daily.last().unwrap().label, "Fri 25");
        assert_eq!(utc.hourly[23], 1);
        let tokyo = compute_stats(&events, 9 * 3600, now, 3);
        assert_eq!(tokyo.daily.last().unwrap().label, "Sat 26");
        assert_eq!(tokyo.hourly[8], 1);
        assert_eq!(tokyo.hourly[23], 0);
    }

    #[test]
    fn streak_survives_until_yesterdays_grace_ends() {
        let today = days_from_civil(2026, 12, 25);
        let now = ts(today, 12);
        let events = vec![
            event(today - 1, 12, "a", "Song", "Artist", 100),
            event(today - 2, 12, "a", "Song", "Artist", 100),
        ];
        let summary = compute_stats(&events, 0, now, 14);
        assert_eq!(summary.streak_days, 2);
        let old = vec![event(today - 2, 12, "a", "Song", "Artist", 100)];
        let broken = compute_stats(&old, 0, now, 14);
        assert_eq!(broken.streak_days, 0);
    }
}
