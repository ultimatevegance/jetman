use crate::{filter::FilterQuery, model::HttpExchange, session::SessionArchive};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, VecDeque},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortColumn {
    #[default]
    Started,
    Method,
    Status,
    ErrorsFirst,
    Host,
    Path,
    Protocol,
    Duration,
    Size,
    Client,
}

impl SortColumn {
    pub fn default_order(self) -> SortOrder {
        match self {
            Self::Started | Self::Duration | Self::Size | Self::Status | Self::ErrorsFirst => {
                SortOrder::Desc
            }
            Self::Method | Self::Host | Self::Path | Self::Protocol | Self::Client => {
                SortOrder::Asc
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Started => "Time",
            Self::Method => "Method",
            Self::Status => "Status",
            Self::ErrorsFirst => "Errors",
            Self::Host => "Host",
            Self::Path => "Path",
            Self::Protocol => "Proto",
            Self::Duration => "Duration",
            Self::Size => "Size",
            Self::Client => "App",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortSpec {
    pub column: SortColumn,
    pub order: SortOrder,
}

impl SortSpec {
    pub const fn new(column: SortColumn, order: SortOrder) -> Self {
        Self { column, order }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    #[default]
    Desc,
}

impl SortOrder {
    pub fn flip(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainBucket {
    pub host: String,
    pub count: usize,
    pub pinned: bool,
    pub has_errors: bool,
    pub has_mutations: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppBucket {
    pub app: String,
    pub count: usize,
    pub pinned: bool,
    pub has_errors: bool,
    pub has_mutations: bool,
}

#[derive(Debug, Clone)]
pub struct ExchangeStore {
    capacity: usize,
    items: VecDeque<HttpExchange>,
    pinned_hosts: BTreeSet<String>,
    pinned_apps: BTreeSet<String>,
    baseline: Vec<HttpExchange>,
}

impl Default for ExchangeStore {
    fn default() -> Self {
        Self::with_capacity(10_000)
    }
}

impl ExchangeStore {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(64),
            items: VecDeque::new(),
            pinned_hosts: BTreeSet::new(),
            pinned_apps: BTreeSet::new(),
            baseline: Vec::new(),
        }
    }

    pub fn upsert(&mut self, exchange: HttpExchange) {
        if let Some(existing) = self.items.iter_mut().rev().find(|e| e.id == exchange.id) {
            *existing = exchange;
            return;
        }
        if self.items.len() >= self.capacity {
            self.items.pop_front();
        }
        self.items.push_back(exchange);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn all(&self) -> &VecDeque<HttpExchange> {
        &self.items
    }

    pub fn get(&self, id: u64) -> Option<&HttpExchange> {
        self.items.iter().rev().find(|e| e.id == id)
    }

    pub fn toggle_pin_host(&mut self, host: &str) {
        if !self.pinned_hosts.remove(host) {
            self.pinned_hosts.insert(host.to_string());
        }
    }

    pub fn is_pinned(&self, host: &str) -> bool {
        self.pinned_hosts.contains(host)
    }

    pub fn toggle_pin_app(&mut self, app: &str) {
        if !self.pinned_apps.remove(app) {
            self.pinned_apps.insert(app.to_string());
        }
    }

    pub fn apps(&self) -> Vec<AppBucket> {
        let mut map: BTreeMap<String, (usize, bool, bool)> = BTreeMap::new();
        for ex in &self.items {
            let app = ex
                .client_app
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Unknown".into());
            let entry = map.entry(app).or_insert((0, false, false));
            entry.0 += 1;
            if ex.status.is_some_and(|s| s >= 400) || ex.error.is_some() {
                entry.1 = true;
            }
            if ex.is_mutated() {
                entry.2 = true;
            }
        }
        let mut list: Vec<AppBucket> = map
            .into_iter()
            .map(|(app, (count, has_errors, has_mutations))| AppBucket {
                pinned: self.pinned_apps.contains(&app),
                app,
                count,
                has_errors,
                has_mutations,
            })
            .collect();
        list.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| a.app.cmp(&b.app))
        });
        list
    }

    pub fn save_baseline(&mut self) {
        self.baseline = self.items.iter().cloned().collect();
    }

    pub fn baseline(&self) -> &[HttpExchange] {
        &self.baseline
    }

    pub fn export_archive(&self, max_exchanges: usize) -> SessionArchive {
        let total = self.items.len();
        let skip = total.saturating_sub(max_exchanges);
        let exchanges = self.items.iter().skip(skip).cloned().collect();
        SessionArchive::new(
            exchanges,
            self.pinned_hosts.iter().cloned().collect(),
            self.pinned_apps.iter().cloned().collect(),
            self.baseline.clone(),
        )
    }

    pub fn load_archive(&mut self, archive: SessionArchive, replace: bool) -> usize {
        if replace {
            self.items.clear();
            self.pinned_hosts.clear();
            self.pinned_apps.clear();
            self.baseline.clear();
        }
        for h in archive.pinned_hosts {
            self.pinned_hosts.insert(h);
        }
        for a in archive.pinned_apps {
            self.pinned_apps.insert(a);
        }
        if !archive.baseline.is_empty() {
            self.baseline = archive.baseline;
        }
        let count = archive.exchanges.len();
        for ex in archive.exchanges {
            self.upsert(ex);
        }
        count
    }

    pub fn domains(&self) -> Vec<DomainBucket> {
        let mut map: BTreeMap<String, (usize, bool, bool)> = BTreeMap::new();
        for ex in &self.items {
            let entry = map.entry(ex.host.clone()).or_insert((0, false, false));
            entry.0 += 1;
            if ex.status.is_some_and(|s| s >= 400) || ex.error.is_some() {
                entry.1 = true;
            }
            if ex.is_mutated() {
                entry.2 = true;
            }
        }
        let mut list: Vec<DomainBucket> = map
            .into_iter()
            .map(|(host, (count, has_errors, has_mutations))| DomainBucket {
                pinned: self.pinned_hosts.contains(&host),
                host,
                count,
                has_errors,
                has_mutations,
            })
            .collect();
        list.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| a.host.cmp(&b.host))
        });
        list
    }

    #[allow(clippy::too_many_arguments)]
    pub fn filtered_sorted_ids(
        &self,
        host_filter: Option<&str>,
        app_filter: Option<&str>,
        pinned_only: bool,
        mutated_only: bool,
        query: &FilterQuery,
        sort_col: SortColumn,
        sort_order: SortOrder,
    ) -> Vec<u64> {
        self.filtered_sorted_ids_multi(
            host_filter,
            app_filter,
            pinned_only,
            mutated_only,
            query,
            &[SortSpec::new(sort_col, sort_order)],
        )
    }

    /// Filters and sorts exchanges using an ordered chain of sort keys (primary, secondary, ...).
    pub fn filtered_sorted_ids_multi(
        &self,
        host_filter: Option<&str>,
        app_filter: Option<&str>,
        pinned_only: bool,
        mutated_only: bool,
        query: &FilterQuery,
        sort_keys: &[SortSpec],
    ) -> Vec<u64> {
        let mut matched: Vec<&HttpExchange> = self
            .items
            .iter()
            .filter(|ex| {
                if let Some(host) = host_filter
                    && ex.host != host
                {
                    return false;
                }
                if let Some(app) = app_filter {
                    let ex_app = ex
                        .client_app
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("Unknown");
                    if ex_app != app {
                        return false;
                    }
                }
                if pinned_only {
                    let ex_app = ex.client_app.as_deref().unwrap_or("Unknown");
                    if !self.pinned_hosts.contains(&ex.host) && !self.pinned_apps.contains(ex_app) {
                        return false;
                    }
                }
                if mutated_only && !ex.is_mutated() {
                    return false;
                }
                query.matches(ex)
            })
            .collect();

        let fallback = [SortSpec::new(SortColumn::Started, SortOrder::Desc)];
        let keys = if sort_keys.is_empty() {
            &fallback[..]
        } else {
            sort_keys
        };

        matched.sort_by(|a, b| {
            for spec in keys {
                let cmp = compare_by_column(a, b, spec.column);
                let ordered = match spec.order {
                    SortOrder::Asc => cmp,
                    SortOrder::Desc => cmp.reverse(),
                };
                if ordered != Ordering::Equal {
                    return ordered;
                }
            }
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.id.cmp(&a.id))
        });

        matched.into_iter().map(|ex| ex.id).collect()
    }
}

fn error_severity_rank(ex: &HttpExchange) -> u16 {
    if ex.error.is_some() || (ex.completed && ex.status.is_none()) {
        600
    } else {
        match ex.status {
            Some(code) if code >= 500 => code,
            Some(code) if code >= 400 => code,
            Some(code) => code,
            None => 100, // in-flight pending
        }
    }
}

fn compare_by_column(a: &HttpExchange, b: &HttpExchange, col: SortColumn) -> Ordering {
    match col {
        SortColumn::Started => a
            .started_at
            .cmp(&b.started_at)
            .then_with(|| a.id.cmp(&b.id)),
        SortColumn::Method => a.method.cmp(&b.method),
        SortColumn::Status => a.status.unwrap_or(0).cmp(&b.status.unwrap_or(0)),
        SortColumn::ErrorsFirst => error_severity_rank(a).cmp(&error_severity_rank(b)),
        SortColumn::Host => a
            .host
            .to_ascii_lowercase()
            .cmp(&b.host.to_ascii_lowercase()),
        SortColumn::Path => a
            .path_and_query()
            .to_ascii_lowercase()
            .cmp(&b.path_and_query().to_ascii_lowercase()),
        SortColumn::Protocol => a.protocol.label().cmp(b.protocol.label()),
        SortColumn::Duration => a
            .timing
            .total_ms
            .unwrap_or(-1.0)
            .total_cmp(&b.timing.total_ms.unwrap_or(-1.0)),
        SortColumn::Size => a.response_body.total_len.cmp(&b.response_body.total_len),
        SortColumn::Client => a
            .client_app
            .as_deref()
            .unwrap_or("Unknown")
            .to_ascii_lowercase()
            .cmp(
                &b.client_app
                    .as_deref()
                    .unwrap_or("Unknown")
                    .to_ascii_lowercase(),
            ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BodyData, ProtocolKind, TimingMetrics};
    use jiff::{SignedDuration, Timestamp};
    use uuid::Uuid;

    fn make_ex(id: u64, offset_secs: i64, status: u16, ms: f64, size: usize) -> HttpExchange {
        HttpExchange {
            id,
            uuid: Uuid::new_v4(),
            started_at: Timestamp::from_second(1_700_000_000 + offset_secs).unwrap()
                + SignedDuration::ZERO,
            client_app: None,
            method: "GET".into(),
            scheme: "https".into(),
            host: format!("h{id}.dev"),
            port: 443,
            path: "/".into(),
            query: None,
            protocol: ProtocolKind::Http1,
            decrypted: true,
            status: Some(status),
            reason: None,
            request_headers: vec![],
            response_headers: vec![],
            request_body: BodyData::default(),
            response_body: BodyData::from_bytes(vec![0u8; size], None),
            ws_frames: vec![],
            timing: TimingMetrics {
                total_ms: Some(ms),
                ..Default::default()
            },
            mutations: vec![],
            upstream: None,
            error: None,
            completed: true,
        }
    }

    #[test]
    fn sorts_by_started_time_duration_and_size() {
        let mut store = ExchangeStore::default();
        store.upsert(make_ex(1, 10, 200, 300.0, 50));
        store.upsert(make_ex(2, 30, 500, 50.0, 500));
        store.upsert(make_ex(3, 20, 404, 150.0, 100));

        let q = FilterQuery::default();
        assert_eq!(
            store.filtered_sorted_ids(
                None,
                None,
                false,
                false,
                &q,
                SortColumn::Started,
                SortOrder::Desc
            ),
            vec![2, 3, 1]
        );
        assert_eq!(
            store.filtered_sorted_ids(
                None,
                None,
                false,
                false,
                &q,
                SortColumn::Started,
                SortOrder::Asc
            ),
            vec![1, 3, 2]
        );
        assert_eq!(
            store.filtered_sorted_ids(
                None,
                None,
                false,
                false,
                &q,
                SortColumn::Duration,
                SortOrder::Desc
            ),
            vec![1, 3, 2]
        );
        assert_eq!(
            store.filtered_sorted_ids(
                None,
                None,
                false,
                false,
                &q,
                SortColumn::Size,
                SortOrder::Asc
            ),
            vec![1, 3, 2]
        );
        assert_eq!(
            store.filtered_sorted_ids(
                None,
                None,
                false,
                false,
                &q,
                SortColumn::Status,
                SortOrder::Desc
            ),
            vec![2, 3, 1]
        );
    }

    #[test]
    fn supports_multi_column_and_errors_first_sorting() {
        let mut store = ExchangeStore::default();
        let mut a = make_ex(1, 10, 200, 120.0, 100);
        a.host = "api.dev".into();
        let mut b = make_ex(2, 20, 200, 450.0, 200);
        b.host = "api.dev".into();
        let mut c = make_ex(3, 30, 502, 40.0, 50);
        c.host = "auth.dev".into();
        let mut d = make_ex(4, 15, 200, 80.0, 50);
        d.host = "auth.dev".into();
        d.status = None;
        d.error = Some("TLS error".into());
        store.upsert(a);
        store.upsert(b);
        store.upsert(c);
        store.upsert(d);

        let q = FilterQuery::default();
        // Multi-sort: Host ASC, then Duration DESC
        assert_eq!(
            store.filtered_sorted_ids_multi(
                None,
                None,
                false,
                false,
                &q,
                &[
                    SortSpec::new(SortColumn::Host, SortOrder::Asc),
                    SortSpec::new(SortColumn::Duration, SortOrder::Desc),
                ],
            ),
            vec![2, 1, 4, 3]
        );

        // ErrorsFirst DESC: connection error (4) > 502 (3) > 200s (newest first: 2, 1)
        assert_eq!(
            store.filtered_sorted_ids_multi(
                None,
                None,
                false,
                false,
                &q,
                &[SortSpec::new(SortColumn::ErrorsFirst, SortOrder::Desc)],
            ),
            vec![4, 3, 2, 1]
        );
    }
}
