use crate::{
    FacetFilter, FilterQuery, HttpExchange, SessionArchive, StatusFilterBucket,
    filter::ProtocolCache, model::app_label,
};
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
    // Kept in item order so all() can still expose the original exchange deque.
    protocols: VecDeque<ProtocolCache>,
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
            protocols: VecDeque::new(),
            pinned_hosts: BTreeSet::new(),
            pinned_apps: BTreeSet::new(),
            baseline: Vec::new(),
        }
    }

    pub fn upsert(&mut self, exchange: HttpExchange) {
        if let Some(index) = self.items.iter().rposition(|e| e.id == exchange.id) {
            self.items[index] = exchange;
            self.protocols[index] = ProtocolCache::default();
            return;
        }
        if self.items.len() >= self.capacity {
            self.items.pop_front();
            self.protocols.pop_front();
        }
        self.items.push_back(exchange);
        self.protocols.push_back(ProtocolCache::default());
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.protocols.clear();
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
        let host = host.to_ascii_lowercase();
        if !self.pinned_hosts.remove(&host) {
            self.pinned_hosts.insert(host);
        }
    }

    pub fn is_pinned(&self, host: &str) -> bool {
        if host.bytes().any(|b| b.is_ascii_uppercase()) {
            self.pinned_hosts.contains(&host.to_ascii_lowercase())
        } else {
            self.pinned_hosts.contains(host)
        }
    }

    pub fn toggle_pin_app(&mut self, app: &str) {
        let app = app_label(app);
        if !self.pinned_apps.remove(app) {
            self.pinned_apps.insert(app.to_string());
        }
    }

    pub fn apps(&self) -> Vec<AppBucket> {
        let mut map: BTreeMap<String, (usize, bool, bool)> = BTreeMap::new();
        for ex in &self.items {
            let app = ex.app_label().to_owned();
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
            self.clear();
            self.pinned_hosts.clear();
            self.pinned_apps.clear();
            self.baseline.clear();
        }
        for h in archive.pinned_hosts {
            self.pinned_hosts.insert(h.to_ascii_lowercase());
        }
        for a in archive.pinned_apps {
            self.pinned_apps.insert(app_label(&a).to_owned());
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
            let entry = map
                .entry(ex.host.to_ascii_lowercase())
                .or_insert((0, false, false));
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
        self.sorted_matches(
            app_filter,
            pinned_only,
            mutated_only,
            sort_keys,
            |ex, protocols| {
                host_filter.is_none_or(|host| ex.host.eq_ignore_ascii_case(host))
                    && query.matches_with_facets(ex, None, protocols)
            },
        )
    }

    /// Filters and sorts exchanges using both IDE-style text `FilterQuery` and visual multi-facet chips.
    pub fn filtered_sorted_ids_with_facets(
        &self,
        app_filter: Option<&str>,
        pinned_only: bool,
        mutated_only: bool,
        query: &FilterQuery,
        facets: &FacetFilter,
        sort_keys: &[SortSpec],
    ) -> Vec<u64> {
        self.sorted_matches(
            app_filter,
            pinned_only,
            mutated_only,
            sort_keys,
            |ex, protocols| query.matches_with_facets(ex, Some(facets), protocols),
        )
    }

    fn sorted_matches(
        &self,
        app_filter: Option<&str>,
        pinned_only: bool,
        mutated_only: bool,
        sort_keys: &[SortSpec],
        matches: impl Fn(&HttpExchange, &ProtocolCache) -> bool,
    ) -> Vec<u64> {
        let app_filter = app_filter.map(app_label);
        debug_assert_eq!(self.items.len(), self.protocols.len());
        let mut matched: Vec<&HttpExchange> = self
            .items
            .iter()
            .zip(&self.protocols)
            .filter(|(ex, protocols)| {
                app_filter.is_none_or(|app| ex.app_label() == app)
                    && (!pinned_only
                        || self.is_pinned(&ex.host)
                        || self.pinned_apps.contains(ex.app_label()))
                    && (!mutated_only || ex.is_mutated())
                    && matches(ex, protocols)
            })
            .map(|(ex, _)| ex)
            .collect();

        let fallback = [SortSpec::new(SortColumn::Started, SortOrder::Desc)];
        let keys = if sort_keys.is_empty() {
            &fallback[..]
        } else {
            sort_keys
        };

        // Imported captures often share a timestamp. Apply every requested
        // column before falling back to IDs in the chosen time direction.
        let oldest_first = keys
            .iter()
            .find(|spec| spec.column == SortColumn::Started)
            .is_some_and(|spec| spec.order == SortOrder::Asc);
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
            if oldest_first {
                a.id.cmp(&b.id)
            } else {
                b.started_at
                    .cmp(&a.started_at)
                    .then_with(|| b.id.cmp(&a.id))
            }
        });

        matched.into_iter().map(|ex| ex.id).collect()
    }
}

fn error_severity_rank(ex: &HttpExchange) -> u16 {
    if StatusFilterBucket::Failed.matches(ex) {
        600
    } else {
        ex.status.unwrap_or(100) // in-flight pending
    }
}

fn compare_by_column(a: &HttpExchange, b: &HttpExchange, col: SortColumn) -> Ordering {
    match col {
        SortColumn::Started => a.started_at.cmp(&b.started_at),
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
            .app_label()
            .to_ascii_lowercase()
            .cmp(&b.app_label().to_ascii_lowercase()),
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
    fn protocol_filters_share_lazy_reads_and_only_recheck_changed_exchanges() {
        use crate::filter::BODY_READS;
        use flate2::{Compression, write::GzEncoder};
        use std::io::Write;

        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ExchangeStore>();
        let mut store = ExchangeStore::default();
        let mut ex = make_ex(1, 1, 200, 0.0, 0);
        let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
        gzip.write_all(br#"{"query":"{user}","jsonrpc":"2.0"}"#)
            .unwrap();
        ex.request_body = BodyData::from_bytes(gzip.finish().unwrap(), Some("gzip".into()));
        store.upsert(ex.clone());
        let mut facets = FacetFilter::default();
        facets.toggle_protocol(ProtocolKind::GraphQl);
        let query = FilterQuery::parse("proto:mcp");
        let both = FilterQuery::parse("proto:gql proto:mcp");
        let search =
            |s: &ExchangeStore| s.filtered_sorted_ids_multi(None, None, false, false, &both, &[]);

        BODY_READS.set(0);
        assert_eq!(
            store.filtered_sorted_ids_multi(None, None, false, false, &FilterQuery::default(), &[]),
            vec![1]
        );
        assert_eq!(BODY_READS.get(), 0);
        assert_eq!(
            store.filtered_sorted_ids_with_facets(None, false, false, &query, &facets, &[]),
            vec![1]
        );
        assert_eq!(BODY_READS.get(), 1);
        store.upsert(make_ex(2, 2, 200, 0.0, 0));
        assert_eq!(search(&store), vec![1]);
        assert_eq!(search(&store), vec![1]);
        assert_eq!(BODY_READS.get(), 2);

        let archive = store.export_archive(2);
        ex.request_body = BodyData::from_bytes(br#"{"query":"{user}"}"#.to_vec(), None);
        store.upsert(ex);
        assert!(search(&store).is_empty());
        assert!(search(&store).is_empty());
        assert_eq!(BODY_READS.get(), 3);
        store.load_archive(archive, true);
        assert_eq!(search(&store), vec![1]);
        assert_eq!(BODY_READS.get(), 5);
    }

    #[test]
    fn protocol_cache_follows_eviction_and_clear() {
        let mut store = ExchangeStore::with_capacity(64);
        let query = FilterQuery::parse("proto:mcp");
        let search =
            |s: &ExchangeStore| s.filtered_sorted_ids_multi(None, None, false, false, &query, &[]);
        for id in 1..=64 {
            let mut ex = make_ex(id, id as i64, 200, 0.0, 0);
            if id == 2 {
                ex.path = "/mcp".into();
            }
            store.upsert(ex);
        }
        assert_eq!(search(&store), vec![2]);
        store.upsert(make_ex(65, 65, 200, 0.0, 0));
        assert_eq!(search(&store), vec![2]);
        store.clear();
        store.upsert(make_ex(2, 2, 200, 0.0, 0));
        assert!(search(&store).is_empty());
    }

    #[test]
    fn archive_pins_buckets_and_filters_use_consistent_labels() {
        let mut store = ExchangeStore::default();
        let mut a = make_ex(1, 1, 200, 0.0, 0);
        a.host = "API.Dev".into();
        a.client_app = Some(" \t".into());
        let mut b = make_ex(2, 2, 404, 0.0, 0);
        b.host = "api.dev".into();
        store.load_archive(
            SessionArchive::new(
                vec![a, b],
                vec!["Api.DEV".into(), "api.dev".into()],
                vec![" ".into()],
                vec![],
            ),
            true,
        );
        assert_eq!(store.get(1).unwrap().host, "API.Dev");
        assert_eq!(store.export_archive(2).pinned_hosts, ["api.dev"]);
        assert!(store.is_pinned("API.DEV"));
        let domains = store.domains();
        assert_eq!(domains.len(), 1);
        assert_eq!(domains[0].host, "api.dev");
        assert_eq!(domains[0].count, 2);
        assert!(domains[0].pinned && domains[0].has_errors);
        let apps = store.apps();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].app, "Unknown");
        assert!(apps[0].pinned);
        let search = |s: &ExchangeStore, app| {
            s.filtered_sorted_ids_multi(
                Some("aPi.Dev"),
                Some(app),
                true,
                false,
                &FilterQuery::parse("unknown"),
                &[],
            )
        };
        store.toggle_pin_app("Unknown");
        assert_eq!(search(&store, "  "), vec![2, 1]);
        store.toggle_pin_host("API.DEV");
        assert!(search(&store, "Unknown").is_empty());
        store.toggle_pin_app("\t");
        assert_eq!(search(&store, "Unknown"), vec![2, 1]);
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
    fn facets_intersect_query_app_pins_and_mutations_before_sorting() {
        use crate::{MutationPhase, MutationStep};
        let mut store = ExchangeStore::default();
        let mut facets = FacetFilter::default();
        for id in 1..=8 {
            let mut ex = make_ex(id, id as i64, if id == 4 { 404 } else { 200 }, id as f64, 0);
            ex.client_app = Some(if id == 5 { "browser" } else { "curl" }.into());
            if id != 6 {
                store.toggle_pin_host(&ex.host);
            }
            if id != 7 {
                ex.mutations.push(MutationStep {
                    rule_name: "mock".into(),
                    action: "replace".into(),
                    phase: MutationPhase::Response,
                    summary: String::new(),
                    before: None,
                    after: None,
                });
            }
            if id != 8 {
                facets.toggle_host(&ex.host.to_ascii_uppercase());
            }
            store.upsert(ex);
        }
        let query = FilterQuery::parse("status:2xx");
        let sort = [
            SortSpec::new(SortColumn::Status, SortOrder::Desc),
            SortSpec::new(SortColumn::Duration, SortOrder::Asc),
        ];
        assert_eq!(
            store.filtered_sorted_ids_with_facets(Some("curl"), true, true, &query, &facets, &sort),
            vec![1, 2, 3]
        );
        assert_eq!(
            store.filtered_sorted_ids_multi(Some("h8.dev"), None, false, false, &query, &sort),
            vec![8]
        );
    }

    #[test]
    fn filtered_time_ties_respect_secondary_columns_before_ids() {
        let mut store = ExchangeStore::default();
        for (id, status) in [(1, 207), (2, 200), (3, 207), (4, 404)] {
            store.upsert(make_ex(id, 1, status, 0., 0));
        }
        let mut facets = FacetFilter::default();
        facets.toggle_status(StatusFilterBucket::Ok2xx);
        let sorted = |keys: &[SortSpec]| {
            store.filtered_sorted_ids_with_facets(
                None,
                false,
                false,
                &FilterQuery::default(),
                &facets,
                keys,
            )
        };
        let oldest = SortSpec::new(SortColumn::Started, SortOrder::Asc);
        let newest = SortSpec::new(SortColumn::Started, SortOrder::Desc);
        let status = SortSpec::new(SortColumn::Status, SortOrder::Asc);
        assert_eq!(sorted(&[oldest]), [1, 2, 3]);
        assert_eq!(sorted(&[newest]), [3, 2, 1]);
        assert_eq!(sorted(&[oldest, status]), [2, 1, 3]);
        assert_eq!(sorted(&[newest, status]), [2, 3, 1]);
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
