use super::*;
use gpui_kit::{
    base::{Scrollbar, ScrollbarMode, TestSupportExt},
    component::tooltip::Tooltip,
};
use jetman_core::{
    AppBucket, DecodedJwt, DecodedProtobufPayload, DomainBucket, FormField, KeyValue, MediaKind,
    ParsedGraphQl, ParsedSetCookie, SortColumn, SortOrder, SortSpec, decode_grpc_or_protobuf,
    extract_jwts, format_bytes, format_duration, format_time_local, inspect_media, parse_form_body,
    parse_graphql, parse_query_params, parse_request_cookies, parse_set_cookies, parse_sse_stream,
    suggested_body_filename,
};

const SPLITTER: f32 = 7.;
const MIN_TABLE: f32 = 252.;
const MIN_INSPECTOR: f32 = 280.;

/// Render saved widths within the current window without overwriting them on resize.
#[derive(Clone, Copy, Debug)]
pub(super) struct TrafficLayout {
    pub tree: f32,
    pub workbench: f32,
    pub inspector: f32,
}

impl TrafficLayout {
    pub fn new(width: f32, split: SplitLayout, tree: f32, inspector: f32) -> Self {
        let min_workbench = match split {
            SplitLayout::Bottom => 460.,
            SplitLayout::Right => MIN_TABLE + SPLITTER + MIN_INSPECTOR,
        };
        let tree = tree.clamp(150., (width - SPLITTER - min_workbench).clamp(150., 380.));
        let workbench = width - tree - SPLITTER;
        let inspector = match split {
            SplitLayout::Bottom => workbench,
            SplitLayout::Right => inspector.clamp(
                MIN_INSPECTOR,
                (workbench - SPLITTER - MIN_TABLE).max(MIN_INSPECTOR),
            ),
        };
        Self {
            tree,
            workbench,
            inspector,
        }
    }
}

enum TreeRows {
    Pinned(Vec<DomainBucket>, Vec<AppBucket>),
    Domains(Vec<DomainBucket>),
    Apps(Vec<AppBucket>),
}

#[derive(IntoElement)]
struct TreeList {
    rows: TreeRows,
    view: Entity<JetMan>,
    palette: Palette,
}

impl RenderOnce for TreeList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Pins stay visible and scroll independently of the two tabs.
        let (id, len, scroll, container) = match &self.rows {
            TreeRows::Pinned(domains, apps) => {
                let handle = window
                    .use_keyed_state("pinned-scroll", cx, |_, _| UniformListScrollHandle::new());
                (
                    "pinned-rows",
                    domains.len() + apps.len(),
                    handle.read(cx).clone(),
                    "pinned-tree",
                )
            }
            rows => {
                // Keep both handles alive when a tab temporarily leaves the tree.
                let handles = window.use_keyed_state("tree-scroll", cx, |_, _| {
                    (
                        UniformListScrollHandle::new(),
                        UniformListScrollHandle::new(),
                    )
                });
                let (domains, apps) = handles.read(cx);
                match rows {
                    TreeRows::Domains(rows) => {
                        ("domain-rows", rows.len(), domains.clone(), "domain-tree")
                    }
                    TreeRows::Apps(rows) => ("app-rows", rows.len(), apps.clone(), "domain-tree"),
                    TreeRows::Pinned(..) => unreachable!(),
                }
            }
        };
        let list = uniform_list(id, len, move |range, _, cx| {
            self.view.update(cx, |app, cx| {
                range
                    .map(|i| app.tree_row(&self.rows, i, self.palette, cx))
                    .collect()
            })
        })
        .track_scroll(&scroll)
        .size_full();

        col()
            .id(container)
            .relative()
            .flex_1()
            .w_full()
            .min_h_0()
            .when(len > 0, |s| {
                s.child(list).child(
                    Scrollbar::vertical(&scroll)
                        .viewport_from_layout()
                        .mode(ScrollbarMode::Hover),
                )
            })
    }
}

impl JetMan {
    pub(super) fn render_traffic(&self, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let layout = TrafficLayout::new(
            width,
            self.split_layout,
            self.tree_width,
            self.inspector_width,
        );
        let tree_dragging = matches!(self.active_drag, Some(ActiveDrag::TreeWidth { .. }));
        let tree_splitter = center()
            .w(px(SPLITTER))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .hover(move |s| s.bg(p.blue.alpha(0.14)))
            .when(tree_dragging, |s| s.bg(p.blue.alpha(0.22)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        app.tree_width = 220.;
                        app.active_drag = None;
                    } else {
                        app.active_drag = Some(ActiveDrag::TreeWidth {
                            start_x: f32::from(e.position.x),
                            start_width: layout.tree,
                        });
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .bg(if tree_dragging { p.blue } else { p.line }),
            );

        let main_split = match self.split_layout {
            SplitLayout::Bottom => {
                let dragging = matches!(self.active_drag, Some(ActiveDrag::InspectorHeight { .. }));
                let h_splitter = center()
                    .w_full()
                    .h(px(SPLITTER))
                    .flex_shrink_0()
                    .cursor_row_resize()
                    .bg(if dragging { p.blue.alpha(0.18) } else { p.soft })
                    .border_t_1()
                    .border_b_1()
                    .border_color(if dragging { p.blue } else { p.line })
                    .hover(move |s| s.bg(p.blue.alpha(0.14)).border_color(p.blue))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, e: &MouseDownEvent, _, cx| {
                            if e.click_count == 2 {
                                app.inspector_height = 320.;
                                app.active_drag = None;
                            } else {
                                app.active_drag = Some(ActiveDrag::InspectorHeight {
                                    start_y: f32::from(e.position.y),
                                    start_height: app.inspector_height,
                                });
                            }
                            cx.notify();
                        }),
                    )
                    .child(div().w(px(36.)).h(px(3.)).rounded(px(2.)).bg(if dragging {
                        p.blue
                    } else {
                        p.muted.alpha(0.45)
                    }));

                col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(self.traffic_table(layout.workbench, p, cx))
                    .child(h_splitter)
                    .child(self.inspector_pane(layout.inspector, p, cx))
            }
            SplitLayout::Right => {
                let dragging = matches!(self.active_drag, Some(ActiveDrag::InspectorWidth { .. }));
                let v_splitter = center()
                    .w(px(SPLITTER))
                    .h_full()
                    .flex_shrink_0()
                    .cursor_col_resize()
                    .bg(if dragging { p.blue.alpha(0.18) } else { p.soft })
                    .border_l_1()
                    .border_r_1()
                    .border_color(if dragging { p.blue } else { p.line })
                    .hover(move |s| s.bg(p.blue.alpha(0.14)).border_color(p.blue))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                            if e.click_count == 2 {
                                app.inspector_width = 480.;
                                app.active_drag = None;
                            } else {
                                app.active_drag = Some(ActiveDrag::InspectorWidth {
                                    start_x: f32::from(e.position.x),
                                    start_width: layout.inspector,
                                });
                            }
                            cx.notify();
                        }),
                    )
                    .child(div().w(px(3.)).h(px(36.)).rounded(px(2.)).bg(if dragging {
                        p.blue
                    } else {
                        p.muted.alpha(0.45)
                    }));

                row()
                    .items_stretch()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(self.traffic_table(
                        layout.workbench - layout.inspector - SPLITTER,
                        p,
                        cx,
                    ))
                    .child(v_splitter)
                    .child(self.inspector_pane(layout.inspector, p, cx))
            }
        };

        row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.domain_tree(layout.tree, p, cx))
            .child(tree_splitter)
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.sort_toolbar(layout.workbench, p, cx))
                    .when(self.filter_bar_open, |s| {
                        s.child(self.filter_toolbar(layout.workbench, p, cx))
                    })
                    .child(main_split),
            )
    }

    fn domain_tree(&self, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let mut domains = self.store.domains();
        let mut apps = self.store.apps();
        let pinned_domains: Vec<_> = domains
            .drain(..domains.partition_point(|d| d.pinned))
            .collect();
        let pinned_apps: Vec<_> = apps.drain(..apps.partition_point(|a| a.pinned)).collect();
        let pinned_count = pinned_domains.len() + pinned_apps.len();
        let domain_count = domains.len();
        let app_count = apps.len();
        let mutated_count = self.store.all().iter().filter(|e| e.is_mutated()).count();

        let filter_row = |id: &'static str,
                          label: &'static str,
                          glyph: Icon,
                          count: usize,
                          active: bool,
                          target: DomainFilter| {
            p.hit(SharedString::from(format!("df-{id}")), label)
                .aria_selected(active)
                .h(px(28.))
                .px(px(8.))
                .gap(px(7.))
                .rounded(px(p.radius.row))
                .when(active, |s| s.bg(p.tint))
                .when(!active, |s| s.hover(move |s| s.bg(p.hover)))
                .child(icon(glyph, 14., if active { p.blue } else { p.muted }))
                .child(
                    text(label, 12., if active { p.ink } else { p.dim }).font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    }),
                )
                .child(spacer())
                .when(count > 0, |s| {
                    s.child(mono(count.to_string(), 11., p.muted))
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.domain_filter = if app.domain_filter == target {
                        DomainFilter::All
                    } else {
                        target
                    };
                    if target == DomainFilter::All {
                        app.selected_app = None;
                        app.facet_filter.hosts.clear();
                    }
                    app.filters_changed(cx);
                }))
        };

        // Domains | Apps segmented switcher
        let mode_pill = |mode: TreeMode, label: &'static str, count: usize| {
            let active = self.tree_mode == mode;
            p.hit(SharedString::from(format!("tmode-{label}")), label)
                .aria_selected(active)
                .flex_1()
                .h(px(24.))
                .gap(px(4.))
                .justify_center()
                .rounded(px(p.radius.pill))
                .when(active, |s| s.bg(p.panel).border_1().border_color(p.edge))
                .when(!active, |s| s.hover(move |s| s.bg(p.hover)))
                .child(
                    text(label, 11.5, if active { p.ink } else { p.muted }).font_weight(
                        if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        },
                    ),
                )
                .when(count > 0, |s| {
                    s.child(mono(count.to_string(), 10., p.muted))
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.tree_mode = mode;
                    cx.notify();
                }))
        };

        let rows = match self.tree_mode {
            TreeMode::Domains => TreeRows::Domains(domains),
            TreeMode::Apps => TreeRows::Apps(apps),
        };

        col()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .p(px(8.))
            .gap(px(8.))
            .child(
                col()
                    .gap(px(2.))
                    .child(filter_row(
                        "all",
                        i18n::t("tree.all"),
                        Icon::Globe,
                        self.store.len(),
                        self.domain_filter == DomainFilter::All
                            && self.facet_filter.hosts.is_empty()
                            && self.selected_app.is_none(),
                        DomainFilter::All,
                    ))
                    .child(filter_row(
                        "mutated",
                        i18n::t("tree.mutated"),
                        Icon::Bolt,
                        mutated_count,
                        self.domain_filter == DomainFilter::Mutated,
                        DomainFilter::Mutated,
                    )),
            )
            .child(divider(p))
            .when(
                pinned_count > 0 || self.domain_filter == DomainFilter::Pinned,
                |s| {
                    s.child(
                        col()
                            .flex_shrink_0()
                            .gap(px(3.))
                            .child(filter_row(
                                "pinned",
                                i18n::t("tree.pinned"),
                                Icon::Pin,
                                pinned_count,
                                self.domain_filter == DomainFilter::Pinned,
                                DomainFilter::Pinned,
                            ))
                            .when(pinned_count > 0, |s| {
                                s.child(col().h(px(pinned_count.min(5) as f32 * 29.)).child(
                                    TreeList {
                                        rows: TreeRows::Pinned(pinned_domains, pinned_apps),
                                        view: cx.entity(),
                                        palette: p,
                                    },
                                ))
                            }),
                    )
                    .child(divider(p))
                },
            )
            .child(
                row()
                    .p(px(3.))
                    .gap(px(3.))
                    .rounded(px(p.radius.pill))
                    .bg(p.soft)
                    .child(mode_pill(
                        TreeMode::Domains,
                        i18n::t("tree.domains"),
                        domain_count,
                    ))
                    .child(mode_pill(TreeMode::Apps, i18n::t("tree.apps"), app_count)),
            )
            .child(TreeList {
                rows,
                view: cx.entity(),
                palette: p,
            })
    }

    fn tree_row(&self, rows: &TreeRows, i: usize, p: Palette, cx: &Context<Self>) -> Div {
        let (domains, apps): (&[DomainBucket], &[AppBucket]) = match rows {
            TreeRows::Pinned(domains, apps) => (domains, apps),
            TreeRows::Domains(domains) => (domains, &[]),
            TreeRows::Apps(apps) => (&[], apps),
        };
        let is_host = i < domains.len();
        let (name, pinned, mutations, errors, count) = if let Some(b) = domains.get(i) {
            (&b.host, b.pinned, b.has_mutations, b.has_errors, b.count)
        } else {
            let b = &apps[i - domains.len()];
            (&b.app, b.pinned, b.has_mutations, b.has_errors, b.count)
        };
        let last_pin = pinned && domains.len() + apps.len() == 1;
        let (pin_id, pin_label, select_id, selected) = if is_host {
            (
                format!("pin-host-{name}"),
                i18n::t(if pinned {
                    "tree.unpin_host"
                } else {
                    "tree.pin_host"
                }),
                format!("host-sel-{name}"),
                self.facet_filter.has_host(name),
            )
        } else {
            (
                format!("pin-app-{name}"),
                i18n::t(if pinned {
                    "tree.unpin_app"
                } else {
                    "tree.pin_app"
                }),
                format!("app-sel-{name}"),
                self.selected_app.as_ref() == Some(name),
            )
        };
        let pin_name = name.clone();
        let pin = p
            .hit(SharedString::from(pin_id), pin_label)
            .aria_selected(pinned)
            .tooltip(move |w, cx| Tooltip::new(pin_label).build(w, cx))
            .size(px(18.))
            .justify_center()
            .rounded(px(4.))
            .child(icon(
                Icon::Pin,
                12.,
                if pinned { p.amber } else { p.muted.alpha(0.45) },
            ))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                if is_host {
                    app.store.toggle_pin_host(&pin_name);
                } else {
                    app.store.toggle_pin_app(&pin_name);
                }
                if last_pin && app.domain_filter == DomainFilter::Pinned {
                    app.domain_filter = DomainFilter::All;
                }
                app.filters_changed(cx);
            }));
        let name = name.clone();
        let select = p
            .hit(SharedString::from(select_id), name.clone())
            .aria_selected(selected)
            .flex_1()
            .min_w_0()
            .gap(px(5.))
            .when(is_host, |s| {
                let hint = i18n::tf("filter.host_hint", &[("host", &name)]);
                s.tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            })
            .when(!is_host, |s| {
                s.child(icon(
                    app_glyph(&name),
                    13.,
                    if selected { p.blue } else { p.muted },
                ))
            })
            .child(
                text(name.clone(), 12., if selected { p.ink } else { p.dim })
                    .truncate()
                    .min_w_0()
                    .flex_1(),
            )
            .when(mutations, |s| s.child(dot(p.amber, 5.)))
            .when(errors, |s| s.child(dot(p.red, 5.)))
            .child(mono(count.to_string(), 10.5, p.muted))
            .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
                if is_host {
                    let mods = e.modifiers();
                    app.select_tree_host(&name, mods.shift || mods.platform || mods.control, cx);
                } else {
                    app.selected_app =
                        (app.selected_app.as_ref() != Some(&name)).then(|| name.clone());
                    app.filters_changed(cx);
                }
            }));

        div().h(px(29.)).w_full().child(
            row()
                .h(px(27.))
                .px(px(6.))
                .gap(px(if is_host { 6. } else { 5. }))
                .rounded(px(p.radius.row))
                .when(selected, |s| s.bg(p.tint))
                .when(!selected, |s| s.hover(move |s| s.bg(p.hover)))
                .child(pin)
                .child(select),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn sort_header_cell(
        &self,
        col: SortColumn,
        label: &'static str,
        resize: Option<ResizableCol>,
        align_right: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let rank_and_spec: Option<(usize, SortSpec)> = self
            .sort_keys
            .iter()
            .enumerate()
            .find(|(_, k)| k.column == col)
            .map(|(i, k)| (i + 1, *k));
        let active = rank_and_spec.is_some();
        let multi = self.sort_keys.len() > 1;
        let fg = if active { p.blue } else { p.muted };
        let mut btn = p
            .hit(
                SharedString::from(format!("sort-{label}")),
                format!("{label} ({})", i18n::t("sort.multi_hint")),
            )
            .aria_selected(active)
            .flex_1()
            .min_w_0()
            .h(px(22.))
            .gap(px(3.))
            .rounded(px(4.))
            .px(px(4.))
            .hover(move |s| s.bg(p.hover))
            .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
                app.toggle_sort(col, e.modifiers().shift, cx);
            }));
        if align_right {
            btn = btn.justify_end();
        }
        btn = btn.child(strong(label, 11., fg).truncate()).when_some(
            rank_and_spec,
            |s, (rank, spec)| {
                let caret = match spec.order {
                    SortOrder::Asc => Icon::Up,
                    SortOrder::Desc => Icon::Down,
                };
                s.child(icon(caret, 10., p.blue)).when(multi, |s| {
                    s.child(mono(rank.to_string(), 9.5, p.blue).font_weight(FontWeight::SEMIBOLD))
                })
            },
        );

        let mut wrapper = row().h_full().min_w_0().child(btn);
        if let Some(rc) = resize {
            let w = self.col_widths.get(rc);
            let dragging = matches!(
                self.active_drag,
                Some(ActiveDrag::ColumnWidth { col: c, .. }) if c == rc
            );
            wrapper = wrapper.w(px(w)).flex_shrink_0().child(
                center()
                    .w(px(6.))
                    .h(px(18.))
                    .flex_shrink_0()
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if e.click_count == 2 {
                                app.col_widths.reset(rc);
                                app.active_drag = None;
                            } else {
                                app.active_drag = Some(ActiveDrag::ColumnWidth {
                                    col: rc,
                                    start_x: f32::from(e.position.x),
                                    start_width: app.col_widths.get(rc),
                                });
                            }
                            cx.notify();
                        }),
                    )
                    .child(div().w(px(1.)).h(px(12.)).rounded(px(1.)).bg(if dragging {
                        p.blue
                    } else {
                        p.line
                    })),
            );
        } else {
            wrapper = wrapper.flex_1();
        }
        wrapper
    }

    fn sort_toolbar(&self, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let presets: [(SortColumn, &str, &str); 7] = [
            (SortColumn::Started, "time", i18n::t("sort.time")),
            (SortColumn::Duration, "dur", i18n::t("sort.duration")),
            (SortColumn::Size, "size", i18n::t("sort.size")),
            (SortColumn::ErrorsFirst, "err", i18n::t("sort.errors")),
            (SortColumn::Host, "host", i18n::t("sort.host")),
            (SortColumn::Client, "app", i18n::t("sort.app")),
            (SortColumn::Method, "method", i18n::t("sort.method")),
        ];

        let mut pills = row().gap(px(4.)).flex_wrap().min_w_0();
        for (col_kind, key_id, label) in presets {
            let match_info = self
                .sort_keys
                .iter()
                .enumerate()
                .find(|(_, k)| k.column == col_kind)
                .map(|(i, k)| (i + 1, k.order));
            let active = match_info.is_some();
            let multi = self.sort_keys.len() > 1;
            pills = pills.child(
                p.hit(
                    SharedString::from(format!("qsort-{key_id}")),
                    format!("{label} ({})", i18n::t("sort.multi_hint")),
                )
                .aria_selected(active)
                .h(px(21.))
                .flex_shrink_0()
                .px(px(7.))
                .gap(px(3.))
                .rounded(px(p.radius.pill))
                .when(active, |s| {
                    s.bg(p.tint).border_1().border_color(p.blue.alpha(0.45))
                })
                .when(!active, |s| s.hover(move |s| s.bg(p.hover)))
                .child(
                    text(label, 11., if active { p.blue } else { p.muted })
                        .whitespace_nowrap()
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        }),
                )
                .when_some(match_info, |s, (rank, order)| {
                    let caret = match order {
                        SortOrder::Asc => Icon::Up,
                        SortOrder::Desc => Icon::Down,
                    };
                    s.child(icon(caret, 9., p.blue)).when(multi, |s| {
                        s.child(
                            mono(rank.to_string(), 9., p.blue).font_weight(FontWeight::SEMIBOLD),
                        )
                    })
                })
                .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
                    if e.modifiers().shift {
                        app.toggle_sort(col_kind, true, cx);
                    } else {
                        app.set_sort_preset(col_kind, cx);
                    }
                })),
            );
        }

        let is_default = self.sort_keys.len() == 1
            && self.sort_keys[0] == SortSpec::new(SortColumn::Started, SortOrder::Desc);
        let multi_chain = if self.sort_keys.len() > 1 && width >= 770. {
            Some(
                self.sort_keys
                    .iter()
                    .map(|k| {
                        let arrow = match k.order {
                            SortOrder::Asc => "↑",
                            SortOrder::Desc => "↓",
                        };
                        let label = presets
                            .iter()
                            .find(|(col, ..)| *col == k.column)
                            .map(|(_, _, label)| *label)
                            .unwrap_or_else(|| {
                                i18n::t(match k.column {
                                    SortColumn::Path => "sort.path",
                                    SortColumn::Protocol => "sort.proto",
                                    _ => "sort.status",
                                })
                            });
                        format!("{label}{arrow}")
                    })
                    .collect::<Vec<_>>()
                    .join(" → "),
            )
        } else {
            None
        };

        let active_facets = self.active_filter_count(cx);
        let filter_toggle = p
            .hit("toggle-filter-bar", i18n::t("filter.toggle_hint"))
            .aria_expanded(self.filter_bar_open)
            // Keep the first selection from wrapping Sort and moving the open menu.
            .when(active_facets == 0 && width < 770., |s| s.mr(px(19.)))
            .tooltip(|w, cx| Tooltip::new(i18n::t("filter.toggle_hint")).build(w, cx))
            .flex_shrink_0()
            .h(px(22.))
            .px(px(8.))
            .gap(px(4.))
            .rounded(px(p.radius.pill))
            .when(self.filter_bar_open || active_facets > 0, |s| {
                s.bg(p.tint).border_1().border_color(p.blue.alpha(0.45))
            })
            .when(!self.filter_bar_open && active_facets == 0, |s| {
                s.bg(p.soft).hover(move |s| s.bg(p.hover))
            })
            .child(icon(
                Icon::Funnel,
                11.,
                if self.filter_bar_open || active_facets > 0 {
                    p.blue
                } else {
                    p.muted
                },
            ))
            .child(
                text(
                    i18n::t("filter.bar"),
                    11.,
                    if self.filter_bar_open || active_facets > 0 {
                        p.blue
                    } else {
                        p.dim
                    },
                )
                .font_weight(FontWeight::MEDIUM),
            )
            .when(active_facets > 0, |s| {
                s.child(
                    center()
                        .min_w(px(15.))
                        .h(px(15.))
                        .px(px(4.))
                        .rounded(px(p.radius.pill))
                        .bg(p.primary)
                        .child(
                            mono(active_facets.to_string(), 9.5, p.on_primary)
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                )
            })
            .on_click(cx.listener(|app, _, _, cx| {
                app.filter_bar_open = !app.filter_bar_open;
                cx.notify();
            }));

        row()
            .w_full()
            .min_h(px(29.))
            .px(px(10.))
            .py(px(3.))
            .gap(px(6.))
            .bg(p.card)
            .border_b_1()
            .border_color(p.line)
            .flex_shrink_0()
            .child(filter_toggle)
            .child(div().w(px(1.)).h(px(14.)).bg(p.line))
            .child(
                text(i18n::t("sort.label"), 11., p.muted)
                    .whitespace_nowrap()
                    .flex_shrink_0(),
            )
            .child(pills)
            .child(spacer())
            .when_some(multi_chain, |s, chain| {
                s.child(mono(chain, 10.5, p.blue).min_w_0().truncate())
            })
            .when(self.sort_keys.len() == 1 && width >= 770., |s| {
                s.child(mono(i18n::t("sort.multi_hint"), 10.5, p.muted).truncate())
            })
            .when(!is_default, |s| {
                s.child(
                    p.hit("qsort-reset", i18n::t("sort.reset"))
                        .flex_shrink_0()
                        .h(px(20.))
                        .px(px(7.))
                        .rounded(px(p.radius.pill))
                        .bg(p.soft)
                        .hover(move |s| s.bg(p.hover))
                        .child(text(i18n::t("sort.reset"), 10.5, p.dim))
                        .on_click(cx.listener(|app, _, _, cx| app.reset_sort(cx))),
                )
            })
    }

    fn traffic_table(&self, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let compact_cols = self.split_layout == SplitLayout::Right;
        let header = row()
            .w_full()
            .h(px(28.))
            .px(px(8.))
            .gap(px(4.))
            .bg(p.soft)
            .border_b_1()
            .border_color(p.line)
            .flex_shrink_0()
            .child(self.sort_header_cell(
                SortColumn::Started,
                i18n::t("sort.started"),
                Some(ResizableCol::Started),
                false,
                p,
                cx,
            ))
            .child(self.sort_header_cell(
                SortColumn::Method,
                i18n::t("sort.method"),
                Some(ResizableCol::Method),
                false,
                p,
                cx,
            ))
            .child(self.sort_header_cell(
                SortColumn::Status,
                i18n::t("sort.status"),
                Some(ResizableCol::Status),
                false,
                p,
                cx,
            ))
            .child(self.sort_header_cell(
                SortColumn::Host,
                i18n::t("sort.host"),
                Some(ResizableCol::Host),
                false,
                p,
                cx,
            ))
            .child(self.sort_header_cell(
                SortColumn::Path,
                i18n::t("sort.path"),
                None,
                false,
                p,
                cx,
            ))
            .when(!compact_cols, |s| {
                s.child(self.sort_header_cell(
                    SortColumn::Protocol,
                    i18n::t("sort.proto"),
                    Some(ResizableCol::Proto),
                    false,
                    p,
                    cx,
                ))
            })
            .child(self.sort_header_cell(
                SortColumn::Duration,
                i18n::t("sort.duration"),
                Some(ResizableCol::Duration),
                true,
                p,
                cx,
            ))
            .when(!compact_cols, |s| {
                s.child(self.sort_header_cell(
                    SortColumn::Size,
                    i18n::t("sort.size"),
                    Some(ResizableCol::Size),
                    true,
                    p,
                    cx,
                ))
            });

        let columns = self.scrollable_columns(header, width, p, cx);
        if self.filtered_ids.is_empty() {
            let empty_title = if self.store.is_empty() {
                i18n::t("empty.listening_title")
            } else {
                i18n::t("empty.no_matches_title")
            };
            let addr_str = self.loopback_addr();
            let empty_detail = if self.store.is_empty() {
                i18n::tf("empty.listening_detail", &[("addr", &addr_str)])
            } else {
                i18n::t("empty.no_matches_detail").into()
            };
            return col()
                .flex_1()
                .min_w(px(MIN_TABLE))
                .min_h(px(150.))
                .overflow_hidden()
                .child(columns)
                .child(
                    scroll("traffic-empty")
                        .px(px(12.))
                        .py(px(10.))
                        .items_center()
                        .gap(px(9.))
                        .child(spacer())
                        .child(
                            col()
                                .items_center()
                                .flex_shrink_0()
                                .gap(px(6.))
                                .when(self.store.is_empty(), |s| {
                                    s.child(icon(Icon::Traffic, 24., p.blue))
                                })
                                .child(strong(empty_title, 14., p.ink).text_center())
                                .child(
                                    text(empty_detail, 12.5, p.muted)
                                        .max_w(px(480.))
                                        .text_center(),
                                ),
                        )
                        .when(!self.store.is_empty(), |s| {
                            s.child(
                                action(
                                    "empty-reset-filters",
                                    i18n::t("filter.clear"),
                                    Some(Icon::X),
                                    true,
                                    p,
                                )
                                .on_click(cx.listener(
                                    |app, _, w, cx| {
                                        app.clear_all_filters(w, cx);
                                    },
                                )),
                            )
                        })
                        .when(self.store.is_empty(), |s| {
                            s.child(
                                row()
                                    .gap(px(10.))
                                    .flex_wrap()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(
                                        action(
                                            "empty-start",
                                            i18n::t("start.nav"),
                                            Some(Icon::Rocket),
                                            true,
                                            p,
                                        )
                                        .on_click(
                                            cx.listener(|app, _, _, cx| {
                                                app.navigate(Page::Start, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        action(
                                            "empty-test",
                                            i18n::t("start.test"),
                                            Some(Icon::Bolt),
                                            false,
                                            p,
                                        )
                                        .on_click(
                                            cx.listener(|app, _, w, cx| app.test_capture(w, cx)),
                                        ),
                                    )
                                    .child(
                                        action(
                                            "empty-copy-env",
                                            i18n::t("empty.copy_env"),
                                            Some(Icon::Terminal),
                                            false,
                                            p,
                                        )
                                        .on_click(
                                            cx.listener(|app, _, _, cx| {
                                                app.copy_targeted_shell_env(cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        action(
                                            "empty-load-sample",
                                            i18n::t("empty.load_sample"),
                                            Some(Icon::Rocket),
                                            false,
                                            p,
                                        )
                                        .on_click(
                                            cx.listener(|app, _, _, cx| {
                                                app.load_sample_session(cx);
                                            }),
                                        ),
                                    ),
                            )
                        })
                        .child(spacer()),
                );
        }

        columns
    }

    fn scrollable_columns(&self, header: Div, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let ids = self.filtered_ids.clone();
        let view = cx.entity();
        let count = ids.len();
        let list = uniform_list("traffic-rows", count, move |range, _, cx| {
            let ids = ids.clone();
            view.update(cx, |app, cx| {
                range
                    .map(|idx| {
                        let id = ids[idx];
                        app.render_traffic_row(id, idx, p, cx).test_support()
                    })
                    .collect()
            })
        })
        .track_scroll(&self.traffic_scroll)
        .w_full()
        .flex_1()
        .min_h_0();

        // The header remains scrollable even when there are no rows. Keep
        // empty-state messages and buttons outside the horizontal viewport.
        let cw = self.col_widths;
        let min_width = cw.started
            + cw.method
            + cw.status
            + cw.host
            + cw.duration
            + 16.
            + 5. * 4.
            + 120.
            + if self.split_layout == SplitLayout::Right {
                0.
            } else {
                cw.proto + cw.size + 2. * 4.
            };
        // GPUI's overlay scrollbar intercepts mouse clicks across the track,
        // including while hidden. Reserve its hit area below the last row.
        let gutter = if width < min_width {
            Scrollbar::width()
        } else {
            px(0.)
        };
        col()
            .when_else(
                count == 0,
                |s| s.h(px(28.) + gutter).flex_shrink_0(),
                |s| s.flex_1().min_h(px(100.)),
            )
            .relative()
            .min_w(px(MIN_TABLE))
            .overflow_hidden()
            .child(
                col()
                    .id("traffic-columns")
                    .role(Role::Table)
                    .aria_label(i18n::t("nav.traffic"))
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .track_scroll(&self.traffic_columns)
                    .child(
                        col()
                            .flex_1()
                            .min_h_0()
                            .min_w(px(min_width))
                            .pb(gutter)
                            .child(header)
                            .when(count > 0, |s| s.child(list)),
                    ),
            )
            .child(Scrollbar::horizontal(&self.traffic_columns).mode(ScrollbarMode::Hover))
    }

    fn render_traffic_row(
        &self,
        id: u64,
        idx: usize,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let container = row().id(("traffic-row", id)).h(px(28.));
        let Some(ex) = self.store.get(id) else {
            return container;
        };
        let cw = self.col_widths;
        let compact_cols = self.split_layout == SplitLayout::Right;
        let selected = self.selected_id == Some(id);
        let zebra = idx % 2 == 1;
        let bg = if selected {
            p.tint
        } else if zebra {
            p.ink.alpha(if p.dark { 0.025 } else { 0.02 })
        } else {
            rgba(0)
        };

        let status = exchange_status_label(ex);
        container
            .role(Role::Row)
            .aria_selected(selected)
            .aria_label(format!(
                "{} {}{} · {} · {}",
                ex.method,
                ex.host,
                ex.path,
                status,
                ex.protocol.label()
            ))
            .w_full()
            .px(px(8.))
            .gap(px(4.))
            .bg(bg)
            .border_b_1()
            .border_color(p.line.alpha(0.45))
            .cursor_pointer()
            .when(!selected, |s| s.hover(move |s| s.bg(p.hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _, _, cx| {
                    if app.selected_id != Some(id) {
                        app.selected_id = Some(id);
                        app.json_collapsed.clear();
                    }
                    if app.store.get(id).is_some_and(|e| {
                        (e.is_sse() || e.protocol == ProtocolKind::WebSocket)
                            && app.inspector_tab == InspectorTab::Overview
                    }) {
                        app.inspector_tab = InspectorTab::Stream;
                    }
                    cx.notify();
                }),
            )
            .child(
                row()
                    .w(px(cw.started))
                    .px(px(4.))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .child(mono(format_time_local(ex.started_at), 11., p.muted)),
            )
            .child(
                row()
                    .w(px(cw.method))
                    .px(px(4.))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .child(method_badge(&ex.method, p)),
            )
            .child(
                row()
                    .w(px(cw.status))
                    .px(px(4.))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .child(status_badge(ex, true, p))
                    .id(("traffic-status", id))
                    .when(StatusFilterBucket::Failed.matches(ex), |s| {
                        s.tooltip(move |w, cx| Tooltip::new(status.clone()).build(w, cx))
                    }),
            )
            .child(
                row()
                    .w(px(cw.host))
                    .px(px(4.))
                    .gap(px(5.))
                    .flex_shrink_0()
                    .min_w_0()
                    .overflow_hidden()
                    .when(ex.is_mutated(), |s| s.child(dot(p.amber, 6.)))
                    .child(text(ex.host.clone(), 12., p.ink).truncate().min_w_0()),
            )
            .child(
                row()
                    .flex_1()
                    .px(px(4.))
                    .min_w_0()
                    .overflow_hidden()
                    .child(mono(ex.path_and_query(), 11.5, p.dim).truncate()),
            )
            .when(!compact_cols, |s| {
                s.child(
                    row()
                        .w(px(cw.proto))
                        .px(px(4.))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .child(protocol_badge(ex.protocol, p)),
                )
            })
            .child(
                row()
                    .w(px(cw.duration))
                    .px(px(4.))
                    .pr(px(10.))
                    .flex_shrink_0()
                    .justify_end()
                    .overflow_hidden()
                    .child(mono(format_duration(ex.timing.total_ms), 11., p.muted)),
            )
            .when(!compact_cols, |s| {
                s.child(
                    row()
                        .w(px(cw.size))
                        .px(px(4.))
                        .pr(px(10.))
                        .flex_shrink_0()
                        .justify_end()
                        .overflow_hidden()
                        .child(mono(format_bytes(ex.response_body.total_len), 11., p.muted)),
                )
            })
    }

    fn inspector_shell(&self, width: f32, p: Palette) -> Div {
        match self.split_layout {
            SplitLayout::Bottom => col()
                .w_full()
                .h(px(self.inspector_height))
                .min_h(px(160.))
                .overflow_hidden()
                .bg(p.card),
            SplitLayout::Right => col()
                .w(px(width))
                .h_full()
                .flex_shrink_0()
                .overflow_hidden()
                .bg(p.card),
        }
    }

    fn layout_toggle_button(&self, p: Palette, cx: &Context<Self>) -> focus::Button {
        let is_right = self.split_layout == SplitLayout::Right;
        let label = if is_right {
            i18n::t("header.split_bottom")
        } else {
            i18n::t("header.split_side")
        };
        p.hit("toggle-split-layout", label)
            .h(px(24.))
            .px(px(8.))
            .gap(px(5.))
            .rounded(px(p.radius.pill))
            .bg(p.surface_alt)
            .hover(move |s| s.bg(p.hover))
            .child(icon(Icon::Collapse, 12., p.dim))
            .child(text(label, 11.5, p.ink))
            .on_click(cx.listener(|app, _, _, cx| {
                app.split_layout = match app.split_layout {
                    SplitLayout::Bottom => SplitLayout::Right,
                    SplitLayout::Right => SplitLayout::Bottom,
                };
                app.persist_layout();
                cx.notify();
            }))
    }

    fn inspector_pane(&self, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let Some(ex) = self.selected_id.and_then(|id| self.store.get(id)) else {
            return self
                .inspector_shell(width, p)
                .child(
                    row()
                        .h(px(34.))
                        .px(px(10.))
                        .border_b_1()
                        .border_color(p.line)
                        .bg(p.soft)
                        .child(
                            text(i18n::t("inspector.title"), 12., p.muted)
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .child(spacer())
                        .child(self.layout_toggle_button(p, cx)),
                )
                .child(empty_state(
                    Icon::Eye,
                    i18n::t("inspector.empty_title"),
                    i18n::t("inspector.empty_detail"),
                    p,
                ));
        };

        let stream_pill = if ex.protocol == ProtocolKind::WebSocket || !ex.ws_frames.is_empty() {
            Some("WS")
        } else if ex.is_sse() {
            Some("SSE")
        } else if ex.is_mcp() {
            Some("MCP")
        } else {
            None
        };
        let compact_tabs = width < 820.;
        let tabs = [
            (
                InspectorTab::Overview,
                i18n::t("inspector.overview_short"),
                None,
            ),
            (InspectorTab::Request, i18n::t("inspector.request"), None),
            (InspectorTab::Response, i18n::t("inspector.response"), None),
            (
                InspectorTab::Stream,
                i18n::t("inspector.stream"),
                stream_pill,
            ),
            (
                InspectorTab::Trace,
                i18n::t("inspector.trace"),
                (!ex.mutations.is_empty()).then(|| i18n::t("inspector.hit")),
            ),
        ];

        let mut tab_strip = row().gap(px(3.)).flex_wrap().min_w_0();
        for (tab, label, pill_hint) in tabs {
            let active = self.inspector_tab == tab;
            tab_strip = tab_strip.child(
                p.hit(SharedString::from(format!("itab-{label}")), label)
                    .aria_selected(active)
                    .h(px(25.))
                    .px(px(8.))
                    .gap(px(4.))
                    .rounded(px(p.radius.pill))
                    .when(active, |s| s.bg(p.panel).border_1().border_color(p.edge))
                    .when(!active, |s| s.hover(move |s| s.bg(p.hover)))
                    .child(
                        text(label, 12., if active { p.ink } else { p.muted })
                            .font_weight(if active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .whitespace_nowrap(),
                    )
                    .when_some(pill_hint, |s, h| {
                        s.child(badge(
                            h,
                            if tab == InspectorTab::Trace {
                                p.amber
                            } else {
                                p.purple
                            },
                            p,
                        ))
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.inspector_tab = tab;
                        cx.notify();
                    })),
            );
        }

        let actions_strip = row()
            .gap(px(4.))
            .flex_shrink_0()
            .when(compact_tabs, |s| s.w_full().flex_wrap().justify_end())
            .child(
                tool(
                    "inspect-repeat",
                    i18n::t("inspector.repeat"),
                    Icon::Refresh,
                    p,
                )
                .size(px(25.))
                .on_click(cx.listener(|app, _, _, cx| app.repeat_selected(cx))),
            )
            .child(
                tool(
                    "inspect-repeat-adv",
                    i18n::t("inspector.repeat_advanced"),
                    Icon::Bolt,
                    p,
                )
                .size(px(25.))
                .on_click(cx.listener(|app, _, _, cx| app.open_repeat_advanced(cx))),
            )
            .child(
                tool(
                    "inspect-mock-local",
                    i18n::t("inspector.mock_local"),
                    Icon::Code,
                    p,
                )
                .size(px(25.))
                .on_click(cx.listener(|app, _, w, cx| app.open_map_local_for_selected(w, cx))),
            )
            .child(
                tool(
                    "inspect-add-bp",
                    i18n::t("inspector.add_bp"),
                    Icon::Pause,
                    p,
                )
                .size(px(25.))
                .on_click(cx.listener(|app, _, _, cx| app.add_breakpoint_for_selected(cx))),
            )
            .child(
                action(
                    "inspect-compose",
                    i18n::t("inspector.compose"),
                    Some(Icon::Compose),
                    false,
                    p,
                )
                .h(px(24.))
                .px(px(8.))
                .on_click(cx.listener(|app, _, w, cx| app.open_selected_in_compose(w, cx))),
            )
            .child(
                tool(
                    "inspect-curl",
                    i18n::t("inspector.copy_curl"),
                    Icon::Copy,
                    p,
                )
                .size(px(25.))
                .on_click(cx.listener(|app, _, _, cx| app.copy_selected_curl(cx))),
            )
            .child(
                p.hit("inspect-fetch", i18n::t("inspector.copy_fetch"))
                    .h(px(24.))
                    .px(px(6.))
                    .rounded(px(p.radius.pill))
                    .hover(move |s| s.bg(p.hover))
                    .child(mono("JS", 11., p.dim).font_weight(FontWeight::SEMIBOLD))
                    .on_click(cx.listener(|app, _, _, cx| app.copy_selected_fetch(cx))),
            )
            .child(
                p.hit("inspect-py", i18n::t("inspector.copy_python"))
                    .h(px(24.))
                    .px(px(6.))
                    .rounded(px(p.radius.pill))
                    .hover(move |s| s.bg(p.hover))
                    .child(mono("Py", 11., p.dim).font_weight(FontWeight::SEMIBOLD))
                    .on_click(cx.listener(|app, _, _, cx| app.copy_selected_python(cx))),
            )
            .child(
                tool(
                    "inspect-har",
                    i18n::t("inspector.copy_har"),
                    Icon::Export,
                    p,
                )
                .size(px(25.))
                .on_click(cx.listener(|app, _, _, cx| app.copy_session_har(cx))),
            )
            .child(self.layout_toggle_button(p, cx));

        let tab_bar = if compact_tabs {
            col()
                .px(px(10.))
                .py(px(6.))
                .gap(px(6.))
                .border_b_1()
                .border_color(p.line)
                .bg(p.soft)
                .flex_shrink_0()
                .child(tab_strip)
                .child(actions_strip)
        } else {
            row()
                .min_h(px(36.))
                .px(px(10.))
                .py(px(4.))
                .gap(px(8.))
                .border_b_1()
                .border_color(p.line)
                .bg(p.soft)
                .flex_shrink_0()
                .child(tab_strip)
                .child(spacer())
                .child(actions_strip)
        };

        let content = match self.inspector_tab {
            InspectorTab::Overview => self.inspect_overview(ex, width, p, cx),
            InspectorTab::Request => self.inspect_request(ex, p, cx),
            InspectorTab::Response => self.inspect_response(ex, p, cx),
            InspectorTab::Stream => self.inspect_stream(ex, p, cx),
            InspectorTab::Trace => self.inspect_trace(ex, p),
        };

        self.inspector_shell(width, p).child(tab_bar).child(
            scroll("inspector-body")
                .p(px(12.))
                .gap(px(12.))
                .child(content),
        )
    }

    fn inspect_overview(
        &self,
        ex: &HttpExchange,
        width: f32,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let total = ex.timing.total_ms.unwrap_or(1.0).max(1.0);
        let phase_bar = |label: &'static str, ms: Option<f64>, color: Rgba| {
            let val = ms.unwrap_or(0.0);
            let pct = ((val / total) as f32).clamp(0.0, 1.0);
            row()
                .gap(px(10.))
                .child(div().w(px(76.)).child(text(label, 12., p.muted)))
                .child(
                    div()
                        .flex_1()
                        .h(px(8.))
                        .rounded(px(4.))
                        .bg(p.ink.alpha(0.07))
                        .overflow_hidden()
                        .when(val > 0.0, |s| {
                            s.child(
                                div()
                                    .h_full()
                                    .min_w(px(4.))
                                    .w(relative(pct))
                                    .rounded(px(4.))
                                    .bg(color),
                            )
                        }),
                )
                .child(
                    div()
                        .w(px(68.))
                        .child(mono(format_duration(ms), 11.5, p.ink)),
                )
        };

        let meta_row = |k: &'static str, v: String| {
            row()
                .gap(px(10.))
                .child(div().w(px(108.)).child(text(k, 12., p.muted)))
                .child(mono(v, 12., p.ink).min_w_0().flex_1())
        };

        let meta_card = card(p)
            .flex_1()
            .p(px(12.))
            .gap(px(6.))
            .child(strong(i18n::t("inspector.metadata"), 12.5, p.ink))
            .child(meta_row(
                i18n::t("inspector.client"),
                ex.client_app
                    .clone()
                    .unwrap_or_else(|| i18n::t("inspector.unknown").into()),
            ))
            .child(meta_row(
                i18n::t("inspector.content_type"),
                ex.content_type().unwrap_or("—").into(),
            ))
            .child(meta_row(
                i18n::t("inspector.upstream"),
                ex.upstream
                    .clone()
                    .unwrap_or_else(|| i18n::t("status.direct").into()),
            ))
            .child(meta_row(
                i18n::t("inspector.tls_inspect"),
                if ex.decrypted {
                    i18n::t("inspector.decrypted").into()
                } else {
                    i18n::t("inspector.passthrough").into()
                },
            ))
            .child(meta_row(
                i18n::t("inspector.rule_hits"),
                i18n::tf(
                    "inspector.mutations_count",
                    &[("count", &ex.mutations.len().to_string())],
                ),
            ))
            .when_some(ex.error.clone(), |s, err| {
                s.child(meta_row(i18n::t("inspector.error"), err))
            });

        let timing_card = card(p)
            .flex_1()
            .p(px(12.))
            .gap(px(7.))
            .child(
                row()
                    .child(strong(i18n::t("inspector.timing"), 12.5, p.ink))
                    .child(spacer())
                    .child(mono(format_duration(ex.timing.total_ms), 12., p.blue)),
            )
            .child(phase_bar("DNS", ex.timing.dns_ms, p.purple))
            .child(phase_bar("TCP", ex.timing.connect_ms, p.blue))
            .child(phase_bar("TLS", ex.timing.tls_ms, p.amber))
            .child(phase_bar("TTFB", ex.timing.ttfb_ms, p.green))
            .child(phase_bar(
                i18n::t("inspector.download"),
                ex.timing.download_ms,
                p.dim,
            ));

        let cards_layout = if width >= 630. {
            row()
                .gap(px(12.))
                .items_start()
                .child(meta_card)
                .child(timing_card)
        } else {
            col().gap(px(10.)).child(meta_card).child(timing_card)
        };

        let host_for_bypass = ex.host.clone();
        let already_bypassed = self.is_host_ssl_bypassed(&ex.host);
        let is_tls_err = ex
            .error
            .as_deref()
            .is_some_and(|e| e.contains("TLS") || e.contains("SSL Pinning"));

        col()
            .gap(px(12.))
            .child(
                row()
                    .gap(px(8.))
                    .when(width < 420., |s| s.flex_wrap())
                    .child(method_badge(&ex.method, p))
                    .child(status_badge(ex, false, p))
                    .child(protocol_badge(ex.protocol, p))
                    .child(mono(ex.url(), 12.5, p.ink).min_w_0().when_else(
                        width < 420.,
                        |s| s.w_full(),
                        |s| s.flex_1(),
                    )),
            )
            .when(is_tls_err && !already_bypassed, |s| {
                let h_btn = host_for_bypass.clone();
                s.child(
                    card(p)
                        .p(px(12.))
                        .border_color(p.amber.alpha(0.5))
                        .bg(p.amber.alpha(0.08))
                        .child(
                            row()
                                .gap(px(10.))
                                .child(icon(Icon::Shield, 18., p.amber))
                                .child(
                                    col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.))
                                        .child(strong(
                                            i18n::tf(
                                                "inspector.ssl_pinning_title",
                                                &[("host", &ex.host)],
                                            ),
                                            12.5,
                                            p.ink,
                                        ))
                                        .child(text(
                                            i18n::t("inspector.ssl_pinning_desc"),
                                            11.5,
                                            p.dim,
                                        )),
                                )
                                .child(
                                    action(
                                        "bypass-ssl-host",
                                        i18n::tf("inspector.bypass_ssl", &[("host", &ex.host)]),
                                        Some(Icon::Shield),
                                        true,
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        move |app, _, _, cx| {
                                            app.add_ssl_bypass_host(h_btn.clone(), cx);
                                        },
                                    )),
                                ),
                        ),
                )
            })
            .child(cards_layout)
    }

    fn inspect_request(&self, ex: &HttpExchange, p: Palette, cx: &Context<Self>) -> Div {
        let jwts = extract_jwts(&ex.request_headers);
        let gql = parse_graphql(ex);
        let proto = decode_grpc_or_protobuf(ex.request_header("content-type"), &ex.request_body);
        let query_params = parse_query_params(ex.query.as_deref());
        let req_cookies = parse_request_cookies(&ex.request_headers);
        let form_fields = parse_form_body(ex.request_header("content-type"), &ex.request_body);

        let mut stack = col().gap(px(10.));
        if let Some(ref g) = gql {
            stack = stack.child(self.graphql_request_card(g, p, cx));
        }
        if let Some(ref pb) = proto {
            stack = stack.child(self.protobuf_card(
                "pb-req",
                "Request Protobuf / gRPC Wire Format",
                pb,
                p,
                cx,
            ));
        }
        for (i, jwt) in jwts.iter().enumerate() {
            stack = stack.child(self.jwt_card(i, jwt, p, cx));
        }
        if !query_params.is_empty() {
            stack = stack.child(kv_table_card(
                i18n::t("inspector.query_params"),
                "qparam",
                &query_params,
                p,
                cx,
            ));
        }
        if !req_cookies.is_empty() {
            stack = stack.child(kv_table_card(
                i18n::t("inspector.req_cookies"),
                "rcookie",
                &req_cookies,
                p,
                cx,
            ));
        }
        if !form_fields.is_empty() {
            stack = stack.child(form_fields_card(&form_fields, p, cx));
        }
        stack
            .child(headers_card(
                "req",
                i18n::t("inspector.req_headers"),
                &ex.request_headers,
                p,
                cx,
            ))
            .child(self.render_body_viewer(
                "req",
                i18n::t("inspector.req_body"),
                &ex.request_body,
                ex.request_header("content-type"),
                &ex.path,
                p,
                cx,
            ))
    }

    fn inspect_response(&self, ex: &HttpExchange, p: Palette, cx: &Context<Self>) -> Div {
        let set_cookies = parse_set_cookies(&ex.response_headers);
        let gql = parse_graphql(ex);
        let proto = decode_grpc_or_protobuf(ex.content_type(), &ex.response_body);
        let mut stack = col().gap(px(10.));
        if let Some(ref pb) = proto {
            stack = stack.child(self.protobuf_card(
                "pb-res",
                "Response Protobuf / gRPC Wire Format",
                pb,
                p,
                cx,
            ));
        }
        if let Some(ref g) = gql
            && (g.response_data.is_some() || g.response_errors.is_some())
        {
            stack = stack.child(self.graphql_response_card(g, p, cx));
        }
        if !set_cookies.is_empty() {
            stack = stack.child(set_cookies_card(&set_cookies, p));
        }
        stack
            .child(headers_card(
                "res",
                i18n::t("inspector.res_headers"),
                &ex.response_headers,
                p,
                cx,
            ))
            .when(ex.response_body.truncated, |s| {
                s.child(
                    row()
                        .px(px(10.))
                        .py(px(6.))
                        .gap(px(8.))
                        .rounded(px(p.radius.row))
                        .bg(p.blue.alpha(0.10))
                        .border_1()
                        .border_color(p.blue.alpha(0.3))
                        .child(icon(Icon::Info, 14., p.blue))
                        .child(text(
                            format!(
                                "Streamed passthrough: showing first {} preview of {} total (full payload forwarded without buffering).",
                                format_bytes(ex.response_body.bytes.len()),
                                format_bytes(ex.response_body.total_len)
                            ),
                            11.5,
                            p.ink,
                        )),
                )
            })
            .child(self.render_body_viewer(
                "res",
                i18n::t("inspector.res_body"),
                &ex.response_body,
                ex.content_type(),
                &ex.path,
                p,
                cx,
            ))
    }

    fn graphql_request_card(&self, gql: &ParsedGraphQl, p: Palette, cx: &Context<Self>) -> Div {
        let mut c = card(p)
            .p(px(10.))
            .gap(px(8.))
            .flex_shrink_0()
            .border_color(p.purple.alpha(0.35))
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(badge("GraphQL", p.purple, p))
                    .child(badge(gql.op_kind.label(), p.blue, p))
                    .when_some(gql.operation_name.clone(), |s, name| {
                        s.child(strong(name, 12.5, p.ink))
                    }),
            )
            .child(
                div()
                    .p(px(8.))
                    .rounded(px(p.radius.row))
                    .bg(p.soft)
                    .child(mono(gql.query.clone(), 11.5, p.ink)),
            );
        if let Some(ref vars) = gql.variables {
            c = c.child(strong("Variables", 11.5, p.muted)).child(
                div().p(px(8.)).rounded(px(p.radius.row)).bg(p.soft).child(
                    json_view::render_json_pretty("gql-vars", vars, &self.json_collapsed, p, cx),
                ),
            );
        }
        c
    }

    fn graphql_response_card(&self, gql: &ParsedGraphQl, p: Palette, cx: &Context<Self>) -> Div {
        let mut c = card(p)
            .p(px(10.))
            .gap(px(8.))
            .flex_shrink_0()
            .border_color(p.purple.alpha(0.35))
            .child(
                row()
                    .gap(px(6.))
                    .child(badge("GraphQL Response", p.purple, p))
                    .when_some(gql.operation_name.clone(), |s, name| {
                        s.child(strong(name, 12.5, p.ink))
                    })
                    .when(gql.response_errors.is_some(), |s| {
                        s.child(badge("HAS ERRORS", p.red, p))
                    }),
            );
        if let Some(ref errs) = gql.response_errors {
            c = c.child(
                div()
                    .p(px(8.))
                    .rounded(px(p.radius.row))
                    .bg(p.red.alpha(0.08))
                    .child(json_view::render_json_pretty(
                        "gql-errs",
                        errs,
                        &self.json_collapsed,
                        p,
                        cx,
                    )),
            );
        }
        if let Some(ref data) = gql.response_data {
            c = c.child(div().p(px(8.)).rounded(px(p.radius.row)).bg(p.soft).child(
                json_view::render_json_pretty("gql-data", data, &self.json_collapsed, p, cx),
            ));
        }
        c
    }

    fn protobuf_card(
        &self,
        scope: &'static str,
        title: &'static str,
        pb: &DecodedProtobufPayload,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let val = pb.as_json_value();
        card(p)
            .p(px(10.))
            .gap(px(8.))
            .flex_shrink_0()
            .border_color(p.blue.alpha(0.35))
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(badge(
                        if pb.is_grpc_framed {
                            "gRPC"
                        } else {
                            "Protobuf"
                        },
                        p.blue,
                        p,
                    ))
                    .child(strong(title, 12., p.ink))
                    .child(badge("Schema-less Wire Decoder", p.green, p))
                    .child(badge(format!("{} frame(s)", pb.frames.len()), p.dim, p)),
            )
            .child(div().p(px(8.)).rounded(px(p.radius.row)).bg(p.soft).child(
                json_view::render_json_pretty(scope, &val, &self.json_collapsed, p, cx),
            ))
    }

    fn jwt_card(&self, idx: usize, jwt: &DecodedJwt, p: Palette, cx: &Context<Self>) -> Div {
        let scope = format!("jwt-{idx}");
        let mut c = card(p)
            .p(px(10.))
            .gap(px(8.))
            .flex_shrink_0()
            .border_color(p.purple.alpha(0.35))
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(icon(Icon::Key, 14., p.purple))
                    .child(strong(format!("JWT Token ({})", jwt.source), 12., p.ink))
                    .when_some(jwt.algorithm.clone(), |s, alg| {
                        s.child(badge(alg, p.purple, p))
                    })
                    .when_some(jwt.subject.clone(), |s, sub| {
                        s.child(badge(format!("sub: {sub}"), p.blue, p))
                    })
                    .when_some(jwt.issuer.clone(), |s, iss| {
                        s.child(badge(format!("iss: {iss}"), p.dim, p))
                    })
                    .child(spacer())
                    .when_some(jwt.expiry_label.clone(), |s, lbl| {
                        s.child(badge(lbl, if jwt.is_expired { p.red } else { p.green }, p))
                    }),
            );
        c = c.child(div().p(px(8.)).rounded(px(p.radius.row)).bg(p.soft).child(
            json_view::render_json_pretty(&scope, &jwt.payload, &self.json_collapsed, p, cx),
        ));
        c
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_body_viewer(
        &self,
        scope: &'static str,
        title: &'static str,
        body: &BodyData,
        content_type: Option<&str>,
        path: &str,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let decoded = if self.body_mode == BodyMode::Hex {
            None
        } else {
            body.decoded_text()
        };
        let parsed_json = decoded
            .as_deref()
            .filter(|_| matches!(self.body_mode, BodyMode::Pretty | BodyMode::Table))
            .and_then(|txt| serde_json::from_str::<serde_json::Value>(txt).ok())
            .map(Arc::new);
        let save_bytes = body.bytes.clone();
        let save_name = suggested_body_filename(path, content_type, scope);

        let mode_btn = |mode: BodyMode, label: &'static str| {
            let active = self.body_mode == mode;
            p.hit(SharedString::from(format!("bmode-{scope}-{label}")), label)
                .h(px(22.))
                .px(px(8.))
                .rounded(px(p.radius.pill))
                .when(active, |s| s.bg(p.tint))
                .when(!active, |s| s.hover(move |s| s.bg(p.hover)))
                .child(text(label, 11.5, if active { p.blue } else { p.muted }))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.body_mode = mode;
                    cx.notify();
                }))
        };

        // Never label an incomplete capture as the full JSON document.
        let copy_json = parsed_json.as_ref().filter(|_| !body.truncated).cloned();

        let body_content: Div = if body.is_empty() {
            div()
                .p(px(10.))
                .rounded(px(p.radius.row))
                .bg(p.soft)
                .child(mono(i18n::t("inspector.empty_body"), 11.5, p.muted))
        } else {
            match self.body_mode {
                BodyMode::Pretty => {
                    if let Some(ref val) = parsed_json {
                        div().p(px(8.)).rounded(px(p.radius.row)).bg(p.soft).child(
                            json_view::render_json_pretty(scope, val, &self.json_collapsed, p, cx),
                        )
                    } else if let Some(info) = inspect_media(content_type, &body.bytes) {
                        let preview_img = match info.kind {
                            MediaKind::Png => Some(ImageFormat::Png),
                            MediaKind::Jpeg => Some(ImageFormat::Jpeg),
                            MediaKind::Gif => Some(ImageFormat::Gif),
                            MediaKind::Webp => Some(ImageFormat::Webp),
                            MediaKind::Svg | MediaKind::Pdf => None,
                        };
                        col()
                            .p(px(12.))
                            .gap(px(10.))
                            .rounded(px(p.radius.row))
                            .bg(p.soft)
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(badge(info.kind.label(), p.blue, p))
                                    .child(mono(info.detail.clone(), 11.5, p.ink))
                                    .child(mono(format_bytes(body.total_len), 11.5, p.muted)),
                            )
                            .when_some(preview_img, |s, fmt| {
                                let image =
                                    Arc::new(gpui::Image::from_bytes(fmt, body.bytes.clone()));
                                s.child(
                                    div()
                                        .max_h(px(260.))
                                        .rounded(px(p.radius.row))
                                        .overflow_hidden()
                                        .border_1()
                                        .border_color(p.line)
                                        .child(
                                            img(image)
                                                .max_w_full()
                                                .max_h(px(240.))
                                                .object_fit(ObjectFit::Contain),
                                        ),
                                )
                            })
                            .when(preview_img.is_none(), |s| {
                                s.child(text(i18n::t("inspector.save_hint"), 11.5, p.muted))
                            })
                    } else {
                        let txt = decoded.unwrap_or_else(|| body.hex_preview(1024));
                        div().p(px(8.)).rounded(px(p.radius.row)).bg(p.soft).child(
                            json_view::plain_preview(scope, truncate_display(&txt, 8000), p),
                        )
                    }
                }
                BodyMode::Table => {
                    if let Some(ref val) = parsed_json {
                        json_view::render_json_table(scope, val, &self.json_collapsed, p, cx)
                    } else {
                        div()
                            .p(px(12.))
                            .rounded(px(p.radius.row))
                            .bg(p.soft)
                            .child(text(i18n::t("inspector.table_json_only"), 12., p.muted))
                    }
                }
                BodyMode::Raw => {
                    let txt = decoded.unwrap_or_else(|| body.hex_preview(1024));
                    div().p(px(8.)).rounded(px(p.radius.row)).bg(p.soft).child(
                        json_view::plain_preview(scope, truncate_display(&txt, 8000), p),
                    )
                }
                BodyMode::Hex => div()
                    .p(px(8.))
                    .rounded(px(p.radius.row))
                    .bg(p.soft)
                    .child(json_view::plain_preview(scope, body.hex_preview(2048), p)),
            }
        };

        card(p)
            .p(px(10.))
            .gap(px(8.))
            .flex_shrink_0()
            .child(
                row()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(strong(
                                format!("{title} ({})", format_bytes(body.total_len)),
                                12.,
                                p.ink,
                            ))
                            .when(parsed_json.is_some(), |s| {
                                s.child(badge("JSON", p.green, p))
                            }),
                    )
                    .child(spacer())
                    .child(
                        row()
                            .gap(px(3.))
                            .flex_wrap()
                            .when_some(copy_json, |s, value| {
                                s.child(
                                    tool(
                                        SharedString::from(format!("jcopy-{scope}")),
                                        i18n::t("inspector.copy_json"),
                                        Icon::Copy,
                                        p,
                                    )
                                    .size(px(22.))
                                    .on_click(cx.listener(
                                        move |app, _, _, cx| {
                                            // Format only on click. Fold markers and the viewport
                                            // limit belong exclusively to the display.
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                format!("{value:#}"),
                                            ));
                                            app.notify_toast(
                                                i18n::t("inspector.json_copied"),
                                                NoticeKind::Success,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                            })
                            .when_some(parsed_json, |s, value| {
                                s.child(
                                    p.hit(
                                        SharedString::from(format!("jexp-{scope}")),
                                        i18n::t("inspector.expand"),
                                    )
                                    .h(px(22.))
                                    .px(px(6.))
                                    .rounded(px(p.radius.pill))
                                    .hover(move |s| s.bg(p.hover))
                                    .child(text(i18n::t("inspector.expand"), 11., p.dim))
                                    .on_click(cx.listener(|app, _, _, cx| app.expand_all_json(cx))),
                                )
                                .child(
                                    p.hit(
                                        SharedString::from(format!("jcol-{scope}")),
                                        i18n::t("inspector.collapse"),
                                    )
                                    .h(px(22.))
                                    .px(px(6.))
                                    .rounded(px(p.radius.pill))
                                    .hover(move |s| s.bg(p.hover))
                                    .child(text(i18n::t("inspector.collapse"), 11., p.dim))
                                    .on_click(cx.listener(
                                        move |app, _, _, cx| {
                                            app.collapse_all_json(&value, cx);
                                        },
                                    )),
                                )
                            })
                            .child(mode_btn(BodyMode::Pretty, i18n::t("inspector.pretty")))
                            .child(mode_btn(BodyMode::Table, i18n::t("inspector.table")))
                            .child(mode_btn(BodyMode::Raw, i18n::t("inspector.raw")))
                            .child(mode_btn(BodyMode::Hex, i18n::t("inspector.hex")))
                            .when(!body.is_empty(), |s| {
                                s.child(
                                    p.hit(
                                        SharedString::from(format!("save-body-{scope}")),
                                        i18n::t("inspector.save"),
                                    )
                                    .h(px(22.))
                                    .px(px(7.))
                                    .gap(px(4.))
                                    .rounded(px(p.radius.pill))
                                    .bg(p.soft)
                                    .hover(move |s| s.bg(p.hover))
                                    .child(icon(Icon::Export, 11., p.dim))
                                    .child(text(i18n::t("inspector.save"), 11., p.dim))
                                    .on_click(cx.listener(
                                        move |app, _, _, cx| {
                                            app.save_body_to_file_dialog(
                                                save_bytes.clone(),
                                                save_name.clone(),
                                                cx,
                                            );
                                        },
                                    )),
                                )
                            }),
                    ),
            )
            .child(body_content)
    }

    fn inspect_stream(&self, ex: &HttpExchange, p: Palette, cx: &Context<Self>) -> Div {
        if ex.protocol == ProtocolKind::WebSocket || !ex.ws_frames.is_empty() {
            let mut list = col().gap(px(6.)).child(
                row()
                    .gap(px(8.))
                    .child(badge(
                        if ex.decrypted {
                            "WSS (Decrypted)"
                        } else {
                            "WS"
                        },
                        p.blue,
                        p,
                    ))
                    .child(badge(format!("{} frames", ex.ws_frames.len()), p.purple, p))
                    .child(mono(ex.url(), 11.5, p.dim).truncate()),
            );

            if ex.ws_frames.is_empty() {
                return list.child(empty_state(
                    Icon::Bolt,
                    "WebSocket upgraded (101)",
                    "Waiting for frames on this socket…",
                    p,
                ));
            }

            for frame in ex.ws_frames.iter().rev().take(120) {
                let is_out = frame.direction == WsDirection::ClientToServer;
                let dir_color = if is_out { p.blue } else { p.green };
                let dir_label = if is_out { "Sent" } else { "Recv" };
                let dir_icon = if is_out {
                    Icon::ArrowUp
                } else {
                    Icon::ArrowDown
                };
                let parsed_frame_json = frame
                    .payload_text
                    .as_deref()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok());

                let mut fcard = card(p).p(px(8.)).gap(px(6.)).child(
                    row()
                        .gap(px(8.))
                        .child(
                            row()
                                .px(px(6.))
                                .h(px(18.))
                                .gap(px(4.))
                                .rounded(px(4.))
                                .bg(dir_color.alpha(0.14))
                                .child(icon(dir_icon, 10., dir_color))
                                .child(
                                    mono(dir_label, 10.5, dir_color)
                                        .font_weight(FontWeight::SEMIBOLD),
                                ),
                        )
                        .child(badge(frame.opcode.label(), p.purple, p))
                        .child(mono(format!("#{}", frame.index), 11., p.muted))
                        .child(spacer())
                        .child(mono(format_bytes(frame.size), 11., p.muted))
                        .child(mono(format_time_local(frame.timestamp), 11., p.muted)),
                );

                if let Some(ref val) = parsed_frame_json {
                    let ws_scope = format!("ws-{}", frame.index);
                    fcard = fcard.child(div().p(px(6.)).rounded(px(p.radius.sm)).bg(p.soft).child(
                        json_view::render_json_pretty(&ws_scope, val, &self.json_collapsed, p, cx),
                    ));
                } else if let Some(ref txt) = frame.payload_text {
                    fcard = fcard.child(
                        div()
                            .p(px(6.))
                            .rounded(px(p.radius.sm))
                            .bg(p.soft)
                            .child(mono(truncate_display(txt, 2000), 11.5, p.ink)),
                    );
                }
                list = list.child(fcard);
            }
            return list;
        }

        let raw = ex.response_body.decoded_text().unwrap_or_default();
        if !ex.is_sse() && !ex.is_mcp() {
            return empty_state(
                Icon::Bolt,
                i18n::t("inspector.stream_empty_title"),
                i18n::t("inspector.stream_empty_desc"),
                p,
            );
        }

        if ex.is_mcp() && !ex.is_sse() {
            return col()
                .gap(px(10.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(badge("MCP / JSON-RPC 2.0", p.purple, p))
                        .child(mono(ex.path.clone(), 12., p.dim)),
                )
                .child(body_card(
                    "JSON-RPC Request",
                    &ex.pretty_request_json().unwrap_or_default(),
                    p,
                ))
                .child(body_card(
                    "JSON-RPC Response",
                    &ex.pretty_response_json().unwrap_or_default(),
                    p,
                ));
        }

        let summary = parse_sse_stream(&raw);
        let mut container = col().gap(px(10.)).child(
            row()
                .gap(px(8.))
                .child(badge(
                    summary
                        .provider_hint
                        .clone()
                        .unwrap_or_else(|| "SSE Stream".into()),
                    p.purple,
                    p,
                ))
                .child(badge(format!("{} frames", summary.frames.len()), p.blue, p))
                .when_some(ex.timing.ttfb_ms, |s, t| {
                    s.child(badge(
                        format!("TTFT {}", format_duration(Some(t))),
                        p.green,
                        p,
                    ))
                })
                .when_some(summary.prompt_tokens, |s, pt| {
                    s.child(badge(
                        format!(
                            "Tokens: {pt} in / {} out",
                            summary.completion_tokens.unwrap_or(0)
                        ),
                        p.amber,
                        p,
                    ))
                }),
        );

        if !summary.reasoning_text.is_empty() {
            container = container.child(body_card(
                "Reasoning / Thinking",
                &summary.reasoning_text,
                p,
            ));
        }
        if !summary.assembled_text.is_empty() {
            container = container.child(body_card(
                "Assembled Assistant Output",
                &summary.assembled_text,
                p,
            ));
        }
        if !summary.tool_calls.is_empty() {
            let mut tc_card =
                card(p)
                    .p(px(10.))
                    .gap(px(6.))
                    .child(strong("Tool Calls", 12., p.ink));
            for tc in &summary.tool_calls {
                tc_card = tc_card.child(
                    col()
                        .p(px(8.))
                        .rounded(px(p.radius.row))
                        .bg(p.soft)
                        .gap(px(4.))
                        .child(
                            mono(format!("fn {}()", tc.name), 12., p.purple)
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(mono(tc.arguments.clone(), 11.5, p.ink)),
                );
            }
            container = container.child(tc_card);
        }
        container
    }

    fn inspect_trace(&self, ex: &HttpExchange, p: Palette) -> Div {
        if ex.mutations.is_empty() {
            return empty_state(
                Icon::Rules,
                i18n::t("inspector.trace_empty_title"),
                i18n::t("inspector.trace_empty_desc"),
                p,
            );
        }
        let mut list = col().gap(px(8.));
        for (i, step) in ex.mutations.iter().enumerate() {
            list = list.child(
                card(p)
                    .p(px(10.))
                    .gap(px(6.))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(badge(format!("#{}", i + 1), p.amber, p))
                            .child(strong(step.rule_name.clone(), 12.5, p.ink))
                            .child(badge(step.action.clone(), p.blue, p))
                            .child(spacer())
                            .child(text(format!("{:?}", step.phase), 11., p.muted)),
                    )
                    .child(text(step.summary.clone(), 12., p.dim))
                    .when_some(step.before.clone(), |s, b| {
                        s.child(
                            row()
                                .p(px(6.))
                                .rounded(px(p.radius.sm))
                                .bg(p.red.alpha(0.10))
                                .child(mono(format!("- {b}"), 11.5, p.red)),
                        )
                    })
                    .when_some(step.after.clone(), |s, a| {
                        s.child(
                            row()
                                .p(px(6.))
                                .rounded(px(p.radius.sm))
                                .bg(p.green.alpha(0.10))
                                .child(mono(format!("+ {a}"), 11.5, p.green)),
                        )
                    }),
            );
        }
        list
    }
}

pub(super) fn headers_card(
    scope: &'static str,
    title: &str,
    headers: &[HeaderEntry],
    p: Palette,
    cx: &Context<JetMan>,
) -> Div {
    let mut c = card(p).p(px(10.)).gap(px(4.)).flex_shrink_0().child(strong(
        format!("{title} ({})", headers.len()),
        12.,
        p.ink,
    ));
    if headers.is_empty() {
        c = c.child(text(i18n::t("inspector.no_headers"), 11.5, p.muted));
    } else {
        for (index, h) in headers.iter().enumerate() {
            // Keep values out of element IDs, tooltips and notifications.
            let cell = |part: &str, hint: &'static str, content: &str| {
                let value = SharedString::from(content.to_owned());
                let copy = value.clone();
                p.hit(
                    SharedString::from(format!("header-{scope}-{index}-{part}")),
                    hint,
                )
                .rounded(px(p.radius.sm))
                .py(px(2.))
                .hover(move |s| s.bg(p.hover))
                .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                .child(if part == "name" {
                    mono(value, 11.5, p.blue).truncate()
                } else {
                    mono(value, 11.5, p.ink).min_w_0().flex_1()
                })
                .on_click(cx.listener(move |app, event: &ClickEvent, _, cx| {
                    if event.click_count() == 2 || matches!(event, ClickEvent::Keyboard(_)) {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                        app.notify_toast(i18n::t("common.copied"), NoticeKind::Success, cx);
                    }
                }))
            };
            c = c.child(
                row()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(p.line.alpha(0.4))
                    .child(
                        cell("name", i18n::t("inspector.copy_header_name"), &h.name)
                            .w(px(180.))
                            .flex_shrink_0(),
                    )
                    .child(
                        cell("value", i18n::t("inspector.copy_header_value"), &h.value)
                            .min_w_0()
                            .flex_1(),
                    ),
            );
        }
    }
    c
}

fn kv_table_card(
    title: &str,
    id_prefix: &'static str,
    entries: &[KeyValue],
    p: Palette,
    cx: &Context<JetMan>,
) -> Div {
    let mut c = card(p).p(px(10.)).gap(px(4.)).flex_shrink_0().child(strong(
        format!("{title} ({})", entries.len()),
        12.,
        p.ink,
    ));
    for (i, kv) in entries.iter().enumerate() {
        let val_copy = kv.value.clone();
        let name_copy = kv.name.clone();
        c = c.child(
            p.hit(
                SharedString::from(format!("{id_prefix}-{i}")),
                format!("Copy {}", kv.name),
            )
            .w_full()
            .gap(px(8.))
            .py(px(3.))
            .px(px(4.))
            .rounded(px(p.radius.sm))
            .border_b_1()
            .border_color(p.line.alpha(0.35))
            .hover(move |s| s.bg(p.hover))
            .child(
                div()
                    .w(px(180.))
                    .flex_shrink_0()
                    .child(mono(kv.name.clone(), 11.5, p.purple).truncate()),
            )
            .child(mono(kv.value.clone(), 11.5, p.ink).min_w_0().flex_1())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(val_copy.clone()));
                app.notify_toast(format!("Copied `{name_copy}`"), NoticeKind::Success, cx);
            })),
        );
    }
    c
}

fn form_fields_card(fields: &[FormField], p: Palette, cx: &Context<JetMan>) -> Div {
    let mut c = card(p).p(px(10.)).gap(px(4.)).flex_shrink_0().child(strong(
        format!("{} ({})", i18n::t("inspector.form_data"), fields.len()),
        12.,
        p.ink,
    ));
    for (i, f) in fields.iter().enumerate() {
        let val_copy = f.value.clone();
        let name_copy = f.name.clone();
        c = c.child(
            p.hit(
                SharedString::from(format!("formf-{i}")),
                format!("Copy {}", f.name),
            )
            .w_full()
            .gap(px(8.))
            .py(px(3.))
            .px(px(4.))
            .rounded(px(p.radius.sm))
            .border_b_1()
            .border_color(p.line.alpha(0.35))
            .hover(move |s| s.bg(p.hover))
            .child(
                div()
                    .w(px(160.))
                    .flex_shrink_0()
                    .child(mono(f.name.clone(), 11.5, p.blue).truncate()),
            )
            .when_some(f.filename.clone(), |s, fname| {
                s.child(badge(fname, p.amber, p))
            })
            .when_some(f.content_type.clone(), |s, ct| s.child(badge(ct, p.dim, p)))
            .child(mono(f.value.clone(), 11.5, p.ink).min_w_0().flex_1())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(val_copy.clone()));
                app.notify_toast(
                    format!("Copied form field `{name_copy}`"),
                    NoticeKind::Success,
                    cx,
                );
            })),
        );
    }
    c
}

fn set_cookies_card(cookies: &[ParsedSetCookie], p: Palette) -> Div {
    let mut c = card(p).p(px(10.)).gap(px(6.)).flex_shrink_0().child(strong(
        format!("{} ({})", i18n::t("inspector.set_cookie"), cookies.len()),
        12.,
        p.ink,
    ));
    for ck in cookies {
        c = c.child(
            col()
                .gap(px(4.))
                .p(px(8.))
                .rounded(px(p.radius.row))
                .bg(p.soft)
                .child(
                    row()
                        .gap(px(6.))
                        .flex_wrap()
                        .child(
                            mono(ck.name.clone(), 11.5, p.blue).font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(mono("=", 11.5, p.muted))
                        .child(
                            mono(ck.value.clone(), 11.5, p.ink)
                                .min_w_0()
                                .flex_1()
                                .truncate(),
                        ),
                )
                .child(
                    row()
                        .gap(px(4.))
                        .flex_wrap()
                        .when(ck.http_only, |s| s.child(badge("HttpOnly", p.green, p)))
                        .when(ck.secure, |s| s.child(badge("Secure", p.green, p)))
                        .when_some(ck.same_site.clone(), |s, ss| {
                            s.child(badge(format!("SameSite={ss}"), p.blue, p))
                        })
                        .when_some(ck.path.clone(), |s, path| {
                            s.child(badge(format!("Path={path}"), p.dim, p))
                        })
                        .when_some(ck.domain.clone(), |s, dom| {
                            s.child(badge(format!("Domain={dom}"), p.dim, p))
                        })
                        .when_some(ck.max_age.clone(), |s, ma| {
                            s.child(badge(format!("Max-Age={ma}s"), p.amber, p))
                        }),
                ),
        );
    }
    c
}

fn body_card(title: &str, body: &str, p: Palette) -> Div {
    card(p)
        .p(px(10.))
        .gap(px(6.))
        .child(strong(title.to_string(), 12., p.ink))
        .child(
            div()
                .p(px(8.))
                .rounded(px(p.radius.row))
                .bg(p.soft)
                .child(mono(truncate_display(body, 6000), 11.5, p.ink)),
        )
}

fn truncate_display(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max_chars).collect();
        format!("{cut}\n… [truncated for preview]")
    }
}

fn app_glyph(name: &str) -> Icon {
    let lower = name.to_ascii_lowercase();
    if lower.contains("ios")
        || lower.contains("ipad")
        || lower.contains("android")
        || lower.contains("lan")
    {
        Icon::Wifi
    } else if lower.contains("curl")
        || lower.contains("node")
        || lower.contains("python")
        || lower.contains("ruby")
    {
        Icon::Terminal
    } else if lower.contains("chrome")
        || lower.contains("safari")
        || lower.contains("firefox")
        || lower.contains("browser")
    {
        Icon::Globe
    } else if lower.contains("agent") || lower.contains("mcp") {
        Icon::Bolt
    } else {
        Icon::Monitor
    }
}

#[cfg(test)]
mod tests {
    use super::{MIN_INSPECTOR, MIN_TABLE, SPLITTER, SplitLayout, TrafficLayout};

    #[test]
    fn saved_pane_sizes_fit_the_minimum_window_in_both_layouts() {
        let width = 900. - 204.; // Minimum window with the sidebar expanded.
        let bottom = TrafficLayout::new(width, SplitLayout::Bottom, 380., 760.);
        assert!(bottom.workbench >= 460.);
        assert_eq!(bottom.inspector, bottom.workbench);
        let side = TrafficLayout::new(width, SplitLayout::Right, 380., 760.);
        assert!(side.tree >= 150.);
        assert!(side.inspector >= MIN_INSPECTOR);
        assert!(side.workbench - side.inspector - SPLITTER >= MIN_TABLE);
        assert_eq!(side.tree + SPLITTER + side.workbench, width);
        let wide = TrafficLayout::new(1650., SplitLayout::Right, 380., 760.);
        assert_eq!((wide.tree, wide.inspector), (380., 760.));
    }
}
