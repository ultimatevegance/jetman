//! Bring external recordings into the same ID space as live proxy and replay events.
use jetman_core::{ExchangeStore, HttpExchange, SessionArchive, import_har};
use std::collections::HashMap;

/// Numeric IDs in a saved session belong to a different run of the app. Keep
/// the UUIDs and match the baseline to the same rows, even on repeated imports.
pub fn merge_session(store: &mut ExchangeStore, mut archive: SessionArchive) -> usize {
    let mut rows: HashMap<_, _> = store
        .all()
        .iter()
        .map(|ex| (ex.uuid, (ex.id, ex.completed)))
        .collect();
    archive.exchanges.retain_mut(|ex| {
        // A later recording can finish a pending request. An older snapshot
        // must never turn a completed request back into a pending one.
        if let Some(&(id, completed)) = rows.get(&ex.uuid) {
            if completed || !ex.completed {
                return false;
            }
            ex.id = id;
        } else {
            ex.id = HttpExchange::allocate_id();
        }
        rows.insert(ex.uuid, (ex.id, ex.completed));
        true
    });
    for ex in &mut archive.baseline {
        ex.id = rows
            .get(&ex.uuid)
            .map_or_else(HttpExchange::allocate_id, |&(id, _)| id);
    }
    store.load_archive(archive, false)
}

pub fn append_har(store: &mut ExchangeStore, raw: &str) -> anyhow::Result<(usize, Option<u64>)> {
    let exchanges = import_har(raw, 0)?;
    let count = exchanges.len();
    let mut first = None;
    for mut exchange in exchanges {
        exchange.id = HttpExchange::allocate_id();
        first.get_or_insert(exchange.id);
        store.upsert(exchange);
    }
    Ok((count, first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetman_core::{FacetFilter, FilterQuery};

    #[test]
    fn restored_and_live_rows_keep_distinct_identities_under_filters() {
        let mut store = ExchangeStore::default();
        let mut live = crate::demo::build_sample_session().remove(0);
        let mut saved = live.clone();
        saved.uuid = uuid::Uuid::new_v4();
        saved.host = "saved.example".into();
        let archive = SessionArchive::new(vec![saved.clone()], vec![], vec![], vec![saved.clone()]);
        assert_eq!(merge_session(&mut store, archive.clone()), 1);
        let id = store.all()[0].id;
        assert_ne!(id, live.id);
        assert_eq!(id, store.baseline()[0].id);
        assert_eq!(store.get(id).unwrap().uuid, saved.uuid);

        let mut facets = FacetFilter::default();
        facets.toggle_host(&saved.host);
        let filter = |store: &ExchangeStore| {
            store.filtered_sorted_ids_with_facets(
                None,
                false,
                false,
                &FilterQuery::default(),
                &facets,
                &[],
            )
        };
        live.completed = false;
        store.upsert(live.clone());
        assert_eq!(filter(&store), [id]);
        live.completed = true;
        store.upsert(live);
        assert_eq!(merge_session(&mut store, archive), 0);
        assert_eq!(store.len(), 2);
        assert_eq!(filter(&store), [id]);
    }

    #[test]
    fn overlapping_sessions_can_complete_but_never_reopen_a_request() {
        let mut store = ExchangeStore::default();
        let mut ex = crate::demo::build_sample_session().remove(0);
        let finished = SessionArchive::new(vec![ex.clone()], vec![], vec![], vec![]);
        ex.completed = false;
        ex.status = None;
        let pending = SessionArchive::new(vec![ex], vec![], vec![], vec![]);
        assert_eq!(merge_session(&mut store, pending.clone()), 1);
        let id = store.all()[0].id;
        assert!(FilterQuery::parse("status:pending").matches(store.get(id).unwrap()));
        assert_eq!(merge_session(&mut store, finished), 1);
        assert_eq!(merge_session(&mut store, pending), 0);
        assert_eq!(store.len(), 1);
        assert!(FilterQuery::parse("status:200").matches(store.get(id).unwrap()));
        assert!(store.get(id).unwrap().completed);
    }

    #[test]
    fn consecutive_har_imports_cannot_replace_earlier_rows() {
        let mut store = ExchangeStore::default();
        let raw = r#"{"log":{"entries":[{"request":{"url":"https://saved.example/one"}}]}}"#;
        let (count, first) = append_har(&mut store, raw).unwrap();
        assert_eq!(count, 1);
        let (_, second) = append_har(&mut store, raw).unwrap();
        assert_ne!(first, second);
        assert_eq!(store.len(), 2);
        assert_eq!(store.get(first.unwrap()).unwrap().path, "/one");
        assert_eq!(
            append_har(&mut store, r#"{"log":{"entries":[]}}"#).unwrap(),
            (0, None)
        );
    }
}
