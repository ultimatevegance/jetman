//! Traffic filters. A menu lists values from the entire capture, so a second
//! choice stays reachable even when the first one narrows the result to zero.
use super::*;
use gpui_kit::{
    base::{Popover, Scrollbar, ScrollbarMode},
    component::{input::Input, tooltip::Tooltip},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn visible_selection(current: Option<u64>, visible: &[u64]) -> Option<u64> {
    current
        .filter(|id| visible.contains(id))
        .or_else(|| visible.first().copied())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Facet {
    Protocol,
    Status,
    Method,
    Host,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    Protocol(ProtocolKind),
    Status(StatusFilterBucket),
    Method(String),
    Host(String, usize),
}

// Use full names in the menu even when the table needs a short badge.
fn protocol_label(protocol: ProtocolKind) -> &'static str {
    match protocol {
        ProtocolKind::HttpsTunnel => i18n::t("filter.https_tunnel"),
        ProtocolKind::GraphQl => i18n::t("filter.graphql"),
        ProtocolKind::WebSocket => i18n::t("filter.websocket"),
        _ => protocol.label(),
    }
}

fn status_label(status: StatusFilterBucket) -> String {
    match status {
        StatusFilterBucket::Failed => i18n::t("filter.fail").into(),
        StatusFilterBucket::Pending => i18n::t("filter.pending").into(),
        _ => status.code_label().into_owned(),
    }
}

impl Choice {
    fn label(&self) -> String {
        match self {
            Self::Protocol(p) => protocol_label(*p).into(),
            Self::Status(s) => status_label(*s),
            Self::Method(m) | Self::Host(m, _) => m.clone(),
        }
    }

    fn selected(&self, filter: &FacetFilter) -> bool {
        match self {
            Self::Protocol(p) => filter.has_protocol(*p),
            Self::Status(s) => filter.has_status(*s),
            Self::Method(m) => filter.has_method(m),
            Self::Host(h, _) => filter.has_host(h),
        }
    }

    fn toggle(&self, filter: &mut FacetFilter) {
        match self {
            Self::Protocol(p) => filter.toggle_protocol(*p),
            Self::Status(s) => filter.toggle_status(*s),
            Self::Method(m) => filter.toggle_method(m),
            Self::Host(h, _) => filter.toggle_host(h),
        }
    }
}

impl Facet {
    fn key(self) -> &'static str {
        match self {
            Self::Protocol => "filter.proto",
            Self::Status => "filter.status",
            Self::Method => "filter.method",
            Self::Host => "filter.host",
        }
    }

    fn clear(self, filter: &mut FacetFilter) {
        match self {
            Self::Protocol => filter.protocols.clear(),
            Self::Status => filter.statuses.clear(),
            Self::Method => filter.methods.clear(),
            Self::Host => filter.hosts.clear(),
        }
    }

    fn summary(self, filter: &FacetFilter) -> (Option<String>, usize) {
        match self {
            Self::Protocol => (
                filter.protocols.first().map(|&p| protocol_label(p).into()),
                filter.protocols.len(),
            ),
            Self::Status => (
                filter.statuses.first().copied().map(status_label),
                filter.statuses.len(),
            ),
            Self::Method => (filter.methods.first().cloned(), filter.methods.len()),
            Self::Host => (filter.hosts.first().cloned(), filter.hosts.len()),
        }
    }

    fn choices(self, store: &ExchangeStore, filter: &FacetFilter, search: &str) -> Vec<Choice> {
        match self {
            Self::Protocol => FacetFilter::ALL_PROTOCOLS
                .into_iter()
                .map(Choice::Protocol)
                .collect(),
            Self::Status => {
                let mut codes: BTreeSet<_> =
                    store.all().iter().filter_map(|ex| ex.status).collect();
                for &s in &filter.statuses {
                    if let StatusFilterBucket::Exact(code) = s {
                        codes.insert(code);
                    }
                }
                StatusFilterBucket::ALL
                    .into_iter()
                    .chain(codes.into_iter().map(StatusFilterBucket::Exact))
                    .map(Choice::Status)
                    .collect()
            }
            Self::Method => {
                let mut other = BTreeSet::new();
                for method in store
                    .all()
                    .iter()
                    .map(|ex| &ex.method)
                    .chain(&filter.methods)
                {
                    if !method.is_empty()
                        && !FacetFilter::COMMON_METHODS
                            .iter()
                            .any(|m| m.eq_ignore_ascii_case(method))
                    {
                        other.insert(method.to_ascii_uppercase());
                    }
                }
                FacetFilter::COMMON_METHODS
                    .into_iter()
                    .map(String::from)
                    .chain(other)
                    .map(Choice::Method)
                    .collect()
            }
            Self::Host => {
                // Keep ordering stable while recording. Include selected names
                // even when their last exchange has fallen out of the store.
                let mut counts = BTreeMap::new();
                for ex in store.all() {
                    *counts.entry(ex.host.to_ascii_lowercase()).or_insert(0) += 1;
                }
                for host in &filter.hosts {
                    counts.entry(host.to_ascii_lowercase()).or_insert(0);
                }
                let needle = search.trim().to_ascii_lowercase();
                counts
                    .into_iter()
                    .filter(|(h, _)| !h.is_empty() && h.contains(&needle))
                    .map(|(h, count)| Choice::Host(h, count))
                    .collect()
            }
        }
    }
}

impl JetMan {
    pub(super) fn active_filter_count(&self, cx: &App) -> usize {
        self.facet_filter.active_count()
            + usize::from(self.selected_app.is_some())
            + usize::from(self.domain_filter != DomainFilter::All)
            + usize::from(!self.search.read(cx).value().trim().is_empty())
    }

    pub(super) fn filter_toolbar(&self, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let compact = width < 660.;
        let clear_width = if compact { 24. } else { 102. };
        let mut bar = row()
            .w_full()
            .flex_shrink_0()
            .px(px(10.))
            .py(px(5.))
            .gap(px(6.))
            .bg(p.card)
            .border_b_1()
            .border_color(p.line);
        for facet in [Facet::Protocol, Facet::Status, Facet::Method, Facet::Host] {
            bar = bar.child(self.facet_button(facet, compact, p, cx));
        }
        // Reserve the clear action's space so the open menu stays under the
        // pointer when the first option is selected or the last one is removed.
        bar.child(
            row()
                .min_w(px(clear_width))
                .when(!compact, |s| s.flex_1())
                .justify_end()
                .when(self.active_filter_count(cx) > 0, |s| {
                    s.child(
                        p.hit("filter-clear-all", i18n::t("filter.clear"))
                            .tooltip(|w, cx| Tooltip::new(i18n::t("filter.clear")).build(w, cx))
                            .h(px(24.))
                            .px(px(6.))
                            .gap(px(4.))
                            .flex_shrink_0()
                            .rounded(px(p.radius.row))
                            .hover(move |s| s.bg(p.hover))
                            .child(icon(Icon::X, 11., p.dim))
                            .when(!compact, |s| {
                                s.child(text(i18n::t("filter.clear"), 11., p.dim))
                            })
                            .on_click(cx.listener(|app, _, w, cx| app.clear_all_filters(w, cx))),
                    )
                }),
        )
    }

    fn facet_button(&self, facet: Facet, compact: bool, p: Palette, cx: &Context<Self>) -> Popover {
        let (first, count) = facet.summary(&self.facet_filter);
        let label = i18n::t(facet.key());
        let view = cx.entity();
        let mut popover = Popover::new(facet.key())
            .offset(px(5.))
            .min_w_0()
            .flex_1()
            .when(facet == Facet::Host && !compact, |s| s.flex_grow(1.45))
            .max_w(px(if facet == Facet::Host { 225. } else { 145. }))
            .trigger_with(move |open, _, _| {
                let active = open || count > 0;
                let color = if active { p.blue } else { p.dim };
                let value = first.unwrap_or_else(|| i18n::t("filter.all").into());
                let hint = if count > 1 {
                    format!("{label}: {value} +{}", count - 1)
                } else {
                    format!("{label}: {value}")
                };
                p.hit(format!("trigger-{}", facet.key()), hint.clone())
                    .aria_expanded(open)
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .w_full()
                    .min_w_0()
                    .h(px(24.))
                    .px(px(if compact { 5. } else { 8. }))
                    .gap(px(4.))
                    .rounded(px(p.radius.row))
                    .border_1()
                    .border_color(if active { p.blue.alpha(0.55) } else { p.edge })
                    .bg(if active { p.tint } else { p.soft })
                    .hover(move |s| s.border_color(p.blue.alpha(0.7)))
                    .child(
                        text(label, 11., color)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(spacer())
                    .when(!compact, |s| {
                        s.child(
                            text(value, 11., if active { p.ink } else { p.muted })
                                .min_w_0()
                                .truncate(),
                        )
                    })
                    .when(count > 1 || (compact && count > 0), |s| {
                        let n = if compact {
                            count.to_string()
                        } else {
                            format!("+{}", count - 1)
                        };
                        s.child(strong(n, 10.5, p.blue).flex_shrink_0())
                    })
                    .child(icon(if open { Icon::Up } else { Icon::Down }, 10., color))
                    .into_any_element()
            })
            .content(move |_, window, cx| {
                view.update(cx, |app, cx| app.facet_menu(facet, count, p, window, cx))
            });
        if facet == Facet::Host {
            let search = self.host_search.clone();
            popover = popover
                .track_focus(&search.focus_handle(cx))
                .on_open_change(move |open, w, cx| {
                    if *open && !search.read(cx).value().is_empty() {
                        search.update(cx, |input, cx| input.set_value("", w, cx));
                    }
                });
        }
        popover
    }

    fn facet_menu(
        &self,
        facet: Facet,
        count: usize,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let search = self.host_search.read(cx).value();
        let choices = facet.choices(&self.store, &self.facet_filter, &search);
        let hosts = facet == Facet::Host;
        let panel = col()
            .w(px(if hosts { 298. } else { 202. }))
            .p(px(5.))
            .bg(p.panel)
            .border_1()
            .border_color(p.edge)
            .rounded(px(p.radius.field))
            .shadow_lg()
            .child(
                row()
                    .h(px(27.))
                    .pl(px(7.))
                    .pr(px(2.))
                    .child(strong(i18n::t(facet.key()), 11.5, p.dim))
                    .child(spacer())
                    .when(count > 0, |s| {
                        s.child(
                            p.hit("clear-facet", i18n::t("filter.all"))
                                .px(px(6.))
                                .h(px(23.))
                                .rounded(px(p.radius.row))
                                .hover(move |s| s.bg(p.hover))
                                .child(text(i18n::t("filter.all"), 11.5, p.blue))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    facet.clear(&mut app.facet_filter);
                                    app.filters_changed(cx);
                                })),
                        )
                    }),
            )
            .when(hosts, |s| {
                s.child(
                    row()
                        .px(px(7.))
                        .gap(px(5.))
                        .h(px(28.))
                        .mb(px(4.))
                        .rounded(px(p.radius.row))
                        .bg(p.soft)
                        .child(icon(Icon::Search, 13., p.muted))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.host_search)
                                    .aria_label(i18n::t("filter.search_hosts"))
                                    .appearance(false)
                                    .text_size(px(12.)),
                            ),
                        ),
                )
            });
        if choices.is_empty() {
            let message = if search.trim().is_empty() {
                "filter.no_hosts"
            } else {
                "filter.no_results"
            };
            return panel.child(text(i18n::t(message), 12., p.muted).p(px(9.)));
        }
        let view = cx.entity();
        let len = choices.len();
        let scroll =
            window.use_keyed_state(format!("scroll-{}-{search}", facet.key()), cx, |_, _| {
                UniformListScrollHandle::new()
            });
        let scroll = scroll.read(cx);
        let list = uniform_list("filter-choices", len, move |range, _, cx| {
            view.update(cx, |app, cx| {
                range
                    .map(|i| {
                        let first_code =
                            facet == Facet::Status && i == StatusFilterBucket::ALL.len();
                        app.choice_row(choices[i].clone(), p, cx)
                            .when(first_code, |s| s.border_t_1().border_color(p.line))
                    })
                    .collect()
            })
        })
        .track_scroll(scroll)
        .size_full();
        panel.child(
            div()
                .relative()
                .h(px(28. * len.min(10) as f32))
                .w_full()
                .when(len > 10, |s| s.pr(Scrollbar::width()))
                .child(list)
                .when(len > 10, |s| {
                    s.child(
                        Scrollbar::vertical(scroll)
                            .viewport_from_layout()
                            .mode(ScrollbarMode::Always),
                    )
                }),
        )
    }

    fn choice_row(&self, choice: Choice, p: Palette, cx: &Context<Self>) -> focus::Button {
        let label = choice.label();
        let key = match &choice {
            Choice::Protocol(protocol) => protocol.label(),
            _ => &label,
        };
        let selected = choice.selected(&self.facet_filter);
        let color = if selected { p.blue } else { p.dim };
        p.hit(format!("filter-option-{key}"), label.clone())
            .role(Role::CheckBox)
            .aria_toggled(selected.into())
            .w_full()
            .h(px(28.))
            .px(px(7.))
            .gap(px(7.))
            .rounded(px(p.radius.row))
            .when(selected, |s| s.bg(p.tint))
            .hover(move |s| s.bg(p.hover))
            .child(
                center()
                    .size(px(14.))
                    .flex_shrink_0()
                    .rounded(px(p.radius.sm))
                    .border_1()
                    .border_color(if selected {
                        p.primary
                    } else {
                        p.muted.alpha(0.65)
                    })
                    .when(selected, |s| {
                        s.bg(p.primary).child(icon(Icon::Check, 10., p.on_primary))
                    }),
            )
            .child(text(label.clone(), 12., color).min_w_0().truncate())
            .when(
                matches!(&choice, Choice::Host(..) | Choice::Method(_)),
                |s| s.tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx)),
            )
            .when_some(
                match &choice {
                    Choice::Host(_, n) => Some(*n),
                    _ => None,
                },
                |s, n| s.child(spacer()).child(mono(n.to_string(), 11., p.muted)),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                choice.toggle(&mut app.facet_filter);
                app.filters_changed(cx);
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Choice, Facet, visible_selection};
    use crate::demo::build_sample_session;
    use jetman_core::{ExchangeStore, FacetFilter, ProtocolKind, StatusFilterBucket};

    #[test]
    fn inspector_keeps_visible_rows_and_clears_hidden_ones() {
        assert_eq!(visible_selection(Some(2), &[3, 2, 1]), Some(2));
        assert_eq!(visible_selection(Some(2), &[3, 1]), Some(3));
        assert_eq!(visible_selection(Some(2), &[]), None);
        assert_eq!(visible_selection(None, &[]), None);
        assert_eq!(visible_selection(None, &[4]), Some(4));
    }

    #[test]
    fn host_menu_searches_the_entire_capture_and_counts_case_insensitively() {
        let mut store = ExchangeStore::default();
        let mut filter = FacetFilter::default();
        let mut ex = build_sample_session().remove(0);
        for id in 1..=40 {
            ex.id = id;
            ex.host = format!("h{id}.test");
            store.upsert(ex.clone());
        }
        ex.id = 41;
        ex.host = "H40.TEST".into();
        store.upsert(ex);
        filter.toggle_method("DELETE");
        let choices = Facet::Host.choices(&store, &filter, "  H40  ");
        assert_eq!(choices, vec![Choice::Host("h40.test".into(), 2)]);
        assert_eq!(Facet::Host.choices(&store, &filter, "").len(), 40);
        assert!(Facet::Host.choices(&store, &filter, "unknown").is_empty());
        choices[0].toggle(&mut filter);
        assert!(filter.has_host("H40.test"));
        store.clear();
        let retained = Facet::Host.choices(&store, &filter, "");
        assert_eq!(retained, vec![Choice::Host("h40.test".into(), 0)]);
        assert!(retained[0].selected(&filter));
        Facet::Host.clear(&mut filter);
        assert!(filter.has_method("DELETE"));
        assert!(Facet::Host.choices(&store, &filter, "").is_empty());
    }

    #[test]
    fn custom_methods_and_exact_statuses_remain_selectable_after_eviction() {
        let mut store = ExchangeStore::default();
        let mut filter = FacetFilter::default();
        for (mut ex, method) in build_sample_session()
            .into_iter()
            .zip(["get", "propfind", "PROPFIND"])
        {
            ex.method = method.into();
            ex.status = Some(207);
            store.upsert(ex);
        }
        let method = Choice::Method("PROPFIND".into());
        let status = Choice::Status(StatusFilterBucket::Exact(207));
        for (facet, choice, offset) in [
            (Facet::Method, method, FacetFilter::COMMON_METHODS.len()),
            (Facet::Status, status, StatusFilterBucket::ALL.len()),
        ] {
            let options = facet.choices(&store, &filter, "");
            assert_eq!(&options[offset..], std::slice::from_ref(&choice));
            choice.toggle(&mut filter);
        }
        store.clear();
        for facet in [Facet::Method, Facet::Status] {
            let choices = facet.choices(&store, &filter, "");
            let last = choices.last().unwrap();
            assert!(last.selected(&filter));
            assert_eq!(facet.summary(&filter), (Some(last.label()), 1));
            last.toggle(&mut filter);
        }
        assert!(filter.is_empty());
        let protocols = Facet::Protocol.choices(&store, &filter, "");
        assert!(protocols.contains(&Choice::Protocol(ProtocolKind::HttpsTunnel)));
    }
}
