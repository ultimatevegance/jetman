use super::*;
use jetman_core::{SchemaChangeKind, compare_sessions, format_duration};

impl JetMan {
    pub(super) fn render_compare(&self, p: Palette, cx: &Context<Self>) -> Div {
        let current: Vec<HttpExchange> = self.store.all().iter().cloned().collect();
        let baseline = self.store.baseline();
        let report = compare_sessions(baseline, &current);

        let top = row()
            .gap(px(8.))
            .child(
                col()
                    .gap(px(2.))
                    .child(strong("Baseline & Schema Drift Diff", 14., p.ink))
                    .child(text(
                        "Save a baseline session, run your updated build, and detect status regressions, latency spikes, and JSON schema drift automatically.",
                        12.,
                        p.muted,
                    )),
            )
            .child(spacer())
            .child(
                action(
                    "save-baseline",
                    format!("Save Baseline ({} reqs)", current.len()),
                    Some(Icon::Check),
                    true,
                    p,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.store.save_baseline();
                    app.sync_mcp_snapshot();
                    app.compare_selected_idx = Some(0);
                    let n = app.store.baseline().len();
                    app.notify_toast(
                        format!("Saved {n} exchanges as baseline snapshot"),
                        NoticeKind::Success,
                        cx,
                    );
                })),
            );

        if baseline.is_empty() {
            return col()
                .flex_1()
                .p(px(16.))
                .gap(px(12.))
                .child(top)
                .child(empty_state(
                    Icon::Compare,
                    "No baseline snapshot yet",
                    "Capture traffic (or load the sample session in Traffic), click 'Save Baseline', then replay/capture new traffic to inspect Schema & Timing Drift.",
                    p,
                ));
        }

        let mut list = col().gap(px(8.));
        for (i, diff) in report.matched.iter().enumerate() {
            let breaking = diff.has_breaking_drift();
            let latency = diff
                .duration_delta_ms
                .map(|d| format!("{:+.0} ms", d))
                .unwrap_or_else(|| "—".into());

            let mut item = card(p).p(px(12.)).gap(px(8.)).child(
                row()
                    .gap(px(8.))
                    .child(strong(diff.endpoint.clone(), 12.5, p.ink))
                    .child(badge(
                        if breaking {
                            "Breaking Drift"
                        } else {
                            "Compatible"
                        },
                        if breaking { p.red } else { p.green },
                        p,
                    ))
                    .child(spacer())
                    .child(mono(
                        format!(
                            "Status: {} → {}",
                            diff.status_left
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| "—".into()),
                            diff.status_right
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| "—".into())
                        ),
                        11.5,
                        p.dim,
                    ))
                    .child(mono(format!("Δ {latency}"), 11.5, p.muted))
                    .child(mono(
                        format!("{} schema diffs", diff.json_drifts.len()),
                        11.5,
                        if diff.json_drifts.is_empty() {
                            p.muted
                        } else {
                            p.amber
                        },
                    )),
            );

            if !diff.json_drifts.is_empty() {
                let mut drifts = col().gap(px(4.));
                for d in diff.json_drifts.iter().take(12) {
                    let (tag, col_color) = match d.kind {
                        SchemaChangeKind::Added => ("ADDED", p.green),
                        SchemaChangeKind::Removed => ("REMOVED", p.red),
                        SchemaChangeKind::TypeChanged => ("TYPE DRIFT", p.red),
                        SchemaChangeKind::ValueChanged => ("CHANGED", p.amber),
                    };
                    drifts = drifts.child(
                        row()
                            .gap(px(8.))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(p.radius.sm))
                            .bg(p.soft)
                            .child(badge(tag, col_color, p))
                            .child(mono(d.path.clone(), 11.5, p.ink))
                            .child(spacer())
                            .child(mono(
                                format!(
                                    "{} → {}",
                                    d.left.as_deref().unwrap_or("∅"),
                                    d.right.as_deref().unwrap_or("∅")
                                ),
                                11.,
                                p.muted,
                            )),
                    );
                }
                item = item.child(drifts);
            }
            let _ = (i, format_duration(diff.duration_delta_ms));
            list = list.child(item);
        }

        col().flex_1().min_h_0().child(
            scroll("compare-page")
                .p(px(16.))
                .gap(px(12.))
                .child(top)
                .child(
                    row()
                        .gap(px(10.))
                        .child(badge(
                            format!("Matched: {}", report.matched.len()),
                            p.blue,
                            p,
                        ))
                        .child(badge(
                            format!("Missing: {}", report.missing_in_candidate.len()),
                            p.amber,
                            p,
                        ))
                        .child(badge(
                            format!("New: {}", report.new_in_candidate.len()),
                            p.green,
                            p,
                        )),
                )
                .child(list),
        )
    }
}
