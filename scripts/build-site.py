#!/usr/bin/env python3
"""Data-driven static website builder & parity validator for JetMan GitHub Pages.

Reads localized content exclusively from `website/locales/*.json` and renders
`site/index.html` plus `site/<locale>/index.html` using `website/template.html`.
Run with `--check` in CI to verify generated HTML matches checked-in files and
all locale catalogs satisfy strict schema parity.
"""

from __future__ import annotations

import argparse
import html
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCALES_DIR = ROOT / "website" / "locales"
TEMPLATE_PATH = ROOT / "website" / "template.html"
SITE_DIR = ROOT / "site"
CANONICAL_ROOT = "https://ultimatevegance.github.io/jetman/"

LOCALES = [
    ("en", "English", "en"),
    ("zh-CN", "简体中文", "zh"),
    ("zh-TW", "繁體中文", "zh"),
    ("ja", "日本語", "en"),
    ("ko", "한국어", "en"),
]

FEATURE_ICONS = [
    '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 2 2 7l10 5 10-5-10-5zM2 17l10 5 10-5M2 12l10 5 10-5"/></svg>',
    '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/></svg>',
    '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M13 2 3 14h9l-1 8 10-12h-9l1-8z"/></svg>',
    '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 9h10M7 13h6M7 17h8"/></svg>',
    '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="6" y="2" width="12" height="20" rx="2"/><path d="M12 18h.01"/></svg>',
    '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1 7 17M17 7l2.1-2.1"/></svg>',
]


def load_catalogs() -> dict[str, dict]:
    catalogs: dict[str, dict] = {}
    for code, _, _ in LOCALES:
        path = LOCALES_DIR / f"{code}.json"
        if not path.is_file():
            raise SystemExit(f"Missing website locale catalog: {path}")
        catalogs[code] = json.loads(path.read_text(encoding="utf-8"))

    baseline = catalogs["en"]
    base_keys = set(baseline.keys())
    for code, data in catalogs.items():
        keys = set(data.keys())
        if keys != base_keys:
            missing = sorted(base_keys - keys)
            extra = sorted(keys - base_keys)
            raise SystemExit(
                f"Locale `{code}` key mismatch: missing={missing}, extra={extra}"
            )
        for list_key in ("shots", "stack_pills", "features", "workflow_steps", "downloads", "faqs"):
            if len(data[list_key]) != len(baseline[list_key]):
                raise SystemExit(
                    f"Locale `{code}` list `{list_key}` length {len(data[list_key])} != {len(baseline[list_key])}"
                )
    return catalogs


def esc(text: str) -> str:
    return html.escape(text, quote=True)


def render_page(
    template: str,
    code: str,
    native_name: str,
    shot_lang: str,
    data: dict,
    is_root: bool,
) -> str:
    root_prefix = "./" if is_root else "../"
    canonical_url = CANONICAL_ROOT if is_root else f"{CANONICAL_ROOT}{code}/"

    hreflangs = "\n  ".join(
        [
            f'<link rel="alternate" hreflang="{c}" href="{CANONICAL_ROOT}{c}/">'
            for c, _, _ in LOCALES
        ]
        + [f'<link rel="alternate" hreflang="x-default" href="{CANONICAL_ROOT}en/">']
    )

    language_options = "\n          ".join(
        f'<option value="{c}">{esc(label)}</option>' for c, label, _ in LOCALES
    )

    shot_buttons = "\n        ".join(
        f'<button type="button" data-shot="{esc(s["id"])}" '
        f'data-caption="{esc(s["caption"])}" '
        f'aria-pressed="{"true" if i == 0 else "false"}">{esc(s["label"])}</button>'
        for i, s in enumerate(data["shots"])
    )

    stack_pills = "\n        ".join(
        f'<span class="pill">{esc(p)}</span>' for p in data["stack_pills"]
    )

    feature_cards = "\n        ".join(
        f'<article class="feature-card">'
        f'<div class="feature-icon">{FEATURE_ICONS[i % len(FEATURE_ICONS)]}</div>'
        f'<h3>{esc(f["title"])}</h3>'
        f'<p>{esc(f["desc"])}</p>'
        f"</article>"
        for i, f in enumerate(data["features"])
    )

    workflow_steps = "\n        ".join(
        f"<li>{esc(step)}</li>" for step in data["workflow_steps"]
    )

    download_rows = "\n        ".join(
        f'<div class="row">'
        f'<strong>{esc(row["platform"])}<small>{esc(row["detail"])}</small></strong>'
        f'<span>{esc(row["arch"])}</span>'
        f'<a href="{esc(row["href"])}" target="_blank" rel="noopener">{esc(row["action"])}</a>'
        f"</div>"
        for row in data["downloads"]
    )

    faq_items = "\n        ".join(
        f"<details><summary>{esc(item['q'])}</summary><p>{esc(item['a'])}</p></details>"
        for item in data["faqs"]
    )

    replacements = {
        "lang": code,
        "root": root_prefix,
        "canonical_root": CANONICAL_ROOT,
        "canonical_url": canonical_url,
        "shot_lang": shot_lang,
        "native_name": esc(native_name),
        "hreflangs": hreflangs,
        "language_options": language_options,
        "shot_buttons": shot_buttons,
        "initial_caption": esc(data["shots"][0]["caption"]),
        "stack_pills": stack_pills,
        "feature_cards": feature_cards,
        "workflow_steps": workflow_steps,
        "download_rows": download_rows,
        "faq_items": faq_items,
    }
    for key, value in data.items():
        if isinstance(value, str):
            replacements[key] = esc(value)

    out = template
    for key, value in replacements.items():
        out = out.replace("{{" + key + "}}", value)
    if "{{" in out or "}}" in out:
        raise SystemExit(f"Unresolved template token in locale `{code}`")
    return out


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--check",
        action="store_true",
        help="Validate locale parity and ensure checked-in site HTML is up to date",
    )
    args = parser.parse_args()

    template = TEMPLATE_PATH.read_text(encoding="utf-8")
    catalogs = load_catalogs()

    targets: list[tuple[Path, str]] = []
    # Root entrypoint mirrors English with auto-redirect script
    targets.append(
        (
            SITE_DIR / "index.html",
            render_page(template, "en", "English", "en", catalogs["en"], is_root=True),
        )
    )
    for code, native_name, shot_lang in LOCALES:
        targets.append(
            (
                SITE_DIR / code / "index.html",
                render_page(
                    template, code, native_name, shot_lang, catalogs[code], is_root=False
                ),
            )
        )

    if args.check:
        stale = []
        for path, expected in targets:
            if not path.is_file() or path.read_text(encoding="utf-8") != expected:
                stale.append(str(path.relative_to(ROOT)))
        if stale:
            raise SystemExit(
                f"Generated site files are out of sync with website/locales: {stale}. "
                "Run `python3 scripts/build-site.py`."
            )
        print(f"Website parity check passed ({len(targets)} HTML entrypoints across {len(LOCALES)} locales).")
        return

    for path, content in targets:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
    print(f"Built {len(targets)} localized HTML pages into {SITE_DIR}.")


if __name__ == "__main__":
    main()
