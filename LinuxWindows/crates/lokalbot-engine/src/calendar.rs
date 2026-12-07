use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, Utc};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use parking_lot::Mutex;

use lokalbot_core::Settings;
use lokalbot_core::calendar::{self as policy, CalendarEvent};
use lokalbot_platform::calendar::{CalendarSources, ParseOptions};

use crate::{EngineEvent, Shared};

const LOCAL_INTERVAL: Duration = Duration::from_secs(60);
const LINK_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CalendarSnapshot {
    pub status: CalendarStatus,
    pub events: Vec<CalendarEvent>,
    pub refreshed_at: Option<DateTime<Utc>>,
    pub link_count: usize,
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CalendarStatus {
    #[default]
    Off,
    NoSources,
    Loading,
    Ready,
    Failed,
}

#[derive(Default)]
pub(crate) struct Calendar {
    state: Mutex<CalendarSnapshot>,
    links: Mutex<Option<Vec<String>>>,
    wake: Mutex<Option<Sender<Wake>>>,
}

enum Wake {
    Refresh,
    Stop,
}

impl Calendar {
    pub fn active_event(&self, settings: &Settings, now: DateTime<Utc>) -> Option<CalendarEvent> {
        if !settings.calendar_detection_enabled {
            return None;
        }
        let state = self.state.lock();
        policy::active_event(&policy::detection_window(&state.events, now), now).cloned()
    }

    pub fn snapshot(&self) -> CalendarSnapshot {
        self.state.lock().clone()
    }

    pub fn reload(&self) {
        *self.links.lock() = None;
        self.refresh();
    }

    pub fn refresh(&self) {
        if let Some(wake) = self.wake.lock().as_ref() {
            let _ = wake.try_send(Wake::Refresh);
        }
    }

    pub fn set_links(&self, links: Vec<String>) -> anyhow::Result<()> {
        crate::secrets::save_calendar_links(&links)?;
        *self.links.lock() = Some(links);
        self.refresh();
        Ok(())
    }

    fn links(&self) -> Vec<String> {
        let mut cached = self.links.lock();
        if let Some(links) = cached.as_ref() {
            return links.clone();
        }
        match crate::secrets::calendar_links() {
            Ok(links) => {
                *cached = Some(links.clone());
                links
            }
            Err(err) => {
                log::warn!("calendar: links could not be read from the credential store: {err:#}");
                *cached = Some(Vec::new());
                Vec::new()
            }
        }
    }
}

pub(crate) fn start(shared: Arc<Shared>) -> CalendarThread {
    let (wake, woken) = bounded(4);
    *shared.calendar.wake.lock() = Some(wake.clone());
    let stopped = Arc::new(AtomicBool::new(false));
    let flag = stopped.clone();
    std::thread::Builder::new()
        .name("lokalbot-calendar".into())
        .spawn(move || run(shared, woken, flag))
        .expect("spawning the calendar thread");
    CalendarThread { wake, stopped }
}

pub(crate) struct CalendarThread {
    wake: Sender<Wake>,
    stopped: Arc<AtomicBool>,
}

impl CalendarThread {
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        let _ = self.wake.try_send(Wake::Stop);
    }
}

#[derive(Default)]
struct Cache {
    links: Option<(Instant, SourceResult)>,
    evolution: Option<(Instant, SourceResult)>,
    outlook: Option<(Instant, SourceResult)>,
    window_day: Option<chrono::NaiveDate>,
}

#[derive(Clone, Default)]
struct SourceResult {
    events: Vec<CalendarEvent>,
    read: usize,
    problems: Vec<String>,
}

fn run(shared: Arc<Shared>, woken: Receiver<Wake>, stopped: Arc<AtomicBool>) {
    let mut cache = Cache::default();
    let mut force = true;
    while !stopped.load(Ordering::Relaxed) {
        refresh(&shared, &mut cache, force);
        force = false;
        match woken.recv_timeout(LOCAL_INTERVAL) {
            Ok(Wake::Refresh) => force = true,
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn refresh(shared: &Shared, cache: &mut Cache, force: bool) {
    let settings = shared.settings();
    let calendar = &shared.calendar;
    if !settings.calendar_detection_enabled {
        *cache = Cache::default();
        publish(shared, CalendarSnapshot::default());
        return;
    }
    let links = calendar.links();
    let evolution = settings.calendar_evolution_enabled && cfg!(target_os = "linux");
    let outlook = settings.calendar_outlook_enabled && cfg!(windows);
    if links.is_empty() && !evolution && !outlook {
        *cache = Cache::default();
        publish(
            shared,
            CalendarSnapshot {
                status: CalendarStatus::NoSources,
                ..Default::default()
            },
        );
        return;
    }
    let today = Local::now().date_naive();
    let force = force || cache.window_day != Some(today);
    cache.window_day = Some(today);
    if calendar.snapshot().status == CalendarStatus::Off
        || (force && calendar.snapshot().status == CalendarStatus::NoSources)
    {
        let mut loading = calendar.snapshot();
        loading.status = CalendarStatus::Loading;
        loading.link_count = links.len();
        publish(shared, loading);
    }

    let options = window(&settings, today);
    let stale = |entry: &Option<(Instant, SourceResult)>, interval: Duration| {
        force
            || entry
                .as_ref()
                .is_none_or(|(at, _)| at.elapsed() >= interval)
    };
    if links.is_empty() {
        cache.links = None;
    } else if stale(&cache.links, LINK_INTERVAL) {
        let report = lokalbot_platform::calendar::fetch(
            &CalendarSources {
                links: links.clone(),
                evolution: false,
                outlook: false,
            },
            &options,
        );
        cache.links = Some((Instant::now(), report.into()));
    }
    if !evolution {
        cache.evolution = None;
    } else if stale(&cache.evolution, LOCAL_INTERVAL) {
        let report = lokalbot_platform::calendar::fetch(
            &CalendarSources {
                links: Vec::new(),
                evolution: true,
                outlook: false,
            },
            &options,
        );
        cache.evolution = Some((Instant::now(), report.into()));
    }
    if !outlook {
        cache.outlook = None;
    } else if stale(&cache.outlook, LOCAL_INTERVAL) {
        let report = lokalbot_platform::calendar::fetch(
            &CalendarSources {
                links: Vec::new(),
                evolution: false,
                outlook: true,
            },
            &options,
        );
        cache.outlook = Some((Instant::now(), report.into()));
    }

    let mut events = Vec::new();
    let mut read = 0;
    let mut problems = Vec::new();
    for (_, result) in cache
        .links
        .iter()
        .chain(cache.evolution.iter())
        .chain(cache.outlook.iter())
    {
        events.extend(result.events.iter().cloned());
        read += result.read;
        problems.extend(result.problems.iter().cloned());
    }
    events.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    let mut seen = std::collections::HashSet::new();
    events.retain(|event| seen.insert(event.external_id.clone()));
    let status = if read == 0 && !problems.is_empty() {
        CalendarStatus::Failed
    } else if read == 0 {
        CalendarStatus::NoSources
    } else {
        CalendarStatus::Ready
    };
    log::debug!(
        "calendar: {} meetings from {read} source(s), {} problem(s)",
        events.len(),
        problems.len()
    );
    publish(
        shared,
        CalendarSnapshot {
            status,
            events,
            refreshed_at: Some(Utc::now()),
            link_count: links.len(),
            problems,
        },
    );
}

impl From<lokalbot_platform::calendar::FetchReport> for SourceResult {
    fn from(report: lokalbot_platform::calendar::FetchReport) -> Self {
        Self {
            events: report.events,
            read: report.sources_read,
            problems: report.problems,
        }
    }
}

fn window(settings: &Settings, today: chrono::NaiveDate) -> ParseOptions {
    let (from, _) = lokalbot_core::time::local_day_bounds(today.pred_opt().unwrap_or(today));
    let last = today
        .checked_add_days(chrono::Days::new(
            lokalbot_core::people::upcoming::WINDOW_DAYS as u64,
        ))
        .unwrap_or(today);
    let (_, to) = lokalbot_core::time::local_day_bounds(last);
    ParseOptions {
        provider: String::new(),
        from,
        to,
        my_addresses: my_addresses(settings),
        calendar_title: None,
        default_zone: None,
    }
}

pub(crate) fn my_addresses(settings: &Settings) -> Vec<String> {
    settings
        .calendar_my_email_addresses
        .split([',', ';', ' ', '\n'])
        .filter_map(lokalbot_core::model::CalendarParticipantIdentity::normalized_email_address)
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct MeetingCalendarLookup {
    pub events: Vec<CalendarEvent>,
    pub sources_available: bool,
    pub problems: Vec<String>,
}

pub fn matching_events(
    events: &[CalendarEvent],
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Vec<CalendarEvent> {
    let grace = chrono::Duration::minutes(10);
    let mut matched: Vec<CalendarEvent> = events
        .iter()
        .filter(|event| {
            !event.title.trim().is_empty()
                && event.end >= start - grace
                && event.start <= end + grace
        })
        .cloned()
        .collect();
    matched.sort_by(|a, b| {
        let overlap = |ev: &CalendarEvent| -> i64 {
            let s = ev.start.max(start);
            let e = ev.end.min(end);
            (e - s).num_seconds().max(0)
        };
        let dist = |ev: &CalendarEvent| -> i64 { (ev.start - start).num_seconds().abs() };
        overlap(b)
            .cmp(&overlap(a))
            .then_with(|| dist(a).cmp(&dist(b)))
            .then_with(|| a.start.cmp(&b.start))
    });
    matched
}

pub fn events_for_meeting(
    settings: &Settings,
    meeting: &lokalbot_core::Meeting,
) -> MeetingCalendarLookup {
    let links = crate::secrets::calendar_links().unwrap_or_default();
    let evolution = settings.calendar_evolution_enabled && cfg!(target_os = "linux");
    let outlook = settings.calendar_outlook_enabled && cfg!(windows);
    let sources = CalendarSources {
        links,
        evolution,
        outlook,
    };
    if sources.is_empty() {
        return MeetingCalendarLookup::default();
    }
    let start = meeting.started_at;
    let end = meeting.ended_at.unwrap_or_else(|| {
        start + chrono::Duration::seconds(meeting.duration_seconds().max(60.0) as i64)
    });
    let (from, _) = lokalbot_core::time::local_day_bounds(start.with_timezone(&Local).date_naive());
    let (_, to) = lokalbot_core::time::local_day_bounds(end.with_timezone(&Local).date_naive());
    let options = ParseOptions {
        provider: String::new(),
        from,
        to,
        my_addresses: my_addresses(settings),
        calendar_title: None,
        default_zone: None,
    };
    let report = lokalbot_platform::calendar::fetch(&sources, &options);
    let events = matching_events(&report.events, start, end);
    MeetingCalendarLookup {
        events,
        sources_available: report.sources_read > 0 || !report.problems.is_empty(),
        problems: report.problems,
    }
}

fn publish(shared: &Shared, snapshot: CalendarSnapshot) {
    let changed = {
        let mut state = shared.calendar.state.lock();
        let changed = *state != snapshot;
        *state = snapshot.clone();
        changed
    };
    if changed {
        shared.emit(EngineEvent::Calendar(snapshot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn my_addresses_are_split_and_normalized() {
        let settings = Settings {
            calendar_my_email_addresses: " Ana@Example.com, ana.work@example.org;\nnot-an-address"
                .into(),
            ..Settings::default()
        };
        assert_eq!(
            my_addresses(&settings),
            ["ana@example.com", "ana.work@example.org"]
        );
    }

    #[test]
    fn the_window_runs_from_yesterday_to_a_week_ahead() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 10).unwrap();
        let options = window(&Settings::default(), today);
        let day = |d| chrono::NaiveDate::from_ymd_opt(2026, 11, d).unwrap();
        assert_eq!(
            options.from,
            lokalbot_core::time::local_day_bounds(day(9)).0
        );
        assert_eq!(options.to, lokalbot_core::time::local_day_bounds(day(17)).1);
    }

    #[test]
    fn matching_events_filters_and_orders_by_overlap_then_start() {
        use chrono::TimeZone as _;
        let start = Utc.with_ymd_and_hms(2026, 11, 29, 10, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 11, 29, 11, 0, 0).unwrap();
        let make = |id: &str, title: &str, s_h: u32, s_m: u32, e_h: u32, e_m: u32| CalendarEvent {
            provider: "outlook".into(),
            external_id: id.into(),
            title: title.into(),
            start: Utc.with_ymd_and_hms(2026, 11, 29, s_h, s_m, 0).unwrap(),
            end: Utc.with_ymd_and_hms(2026, 11, 29, e_h, e_m, 0).unwrap(),
            source_calendar_title: None,
            meeting_url: None,
            participant_names: Vec::new(),
            participant_identities: Vec::new(),
            agenda: None,
        };
        let events = vec![
            make("far", "Too Far", 12, 0, 13, 0),
            make("empty", "   ", 10, 0, 11, 0),
            make("grace", "Grace Touch", 11, 5, 11, 30),
            make("partial", "Partial Overlap", 10, 30, 11, 30),
            make("exact", "Exact Match", 10, 0, 11, 0),
        ];
        let matched = matching_events(&events, start, end);
        let ids: Vec<&str> = matched.iter().map(|e| e.external_id.as_str()).collect();
        assert_eq!(ids, vec!["exact", "partial", "grace"]);
    }
}
