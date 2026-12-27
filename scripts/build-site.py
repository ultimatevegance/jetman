#!/usr/bin/env python3
"""Data-driven static website builder & parity validator for JetMan GitHub Pages.

Reads localized content exclusively from `website/locales/*.json` and renders
`site/index.html` plus `site/<locale>/index.html` using `website/template.html`.
Run with `--check` in CI to verify generated HTML matches checked-in files and
all locale catalogs satisfy strict schema parity.
"""

from __future__ import annotations

import argparse
import hashlib
import html
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCALES_DIR = ROOT / "website" / "locales"
TEMPLATE_PATH = ROOT / "website" / "template.html"
SITE_DIR = ROOT / "site"
CANONICAL_ROOT = "https://ultimatevegance.github.io/jetman/"
RELEASE_TAG = "v0.1.0"
RELEASES_URL = "https://github.com/ultimatevegance/jetman/releases"
DOWNLOAD_URL = f"{RELEASES_URL}/download/{RELEASE_TAG}"

LOCALES = [
    ("en", "English", "en"),
    ("zh-CN", "简体中文", "zh"),
    ("zh-TW", "繁體中文", "zh"),
    ("ja", "日本語", "en"),
    ("ko", "한국어", "en"),
]

SHOT_ICONS = {
    "traffic": "broadcast",
    "compose": "paper-plane-tilt",
    "rules": "git-branch",
    "mobile": "device-mobile",
    "settings": "gear-six",
}
FEATURE_ICONS = (
    "wave-sine", "hard-drives", "brackets-curly",
    "clock-counter-clockwise", "device-mobile", "git-diff",
)
PLATFORM_ASSETS = (
    ("apple-logo", "macos-arm64.dmg"),
    ("apple-logo", "macos-x64.dmg"),
    ("windows-logo", "windows-x64.zip"),
    ("linux-logo", "linux-x64.tar.gz"),
)


def check_assets() -> None:
    assets = SITE_DIR / "assets"
    required = [
        "jetman.png", "manrope-latin.woff2", "icons.svg", "site.css",
        "site.js", "preferences.js", "prism-light.webp", "prism-dark.webp",
        "bench-light.webp", "bench-dark.webp",
    ]
    required.extend(
        f"shots/{shot}-{theme}-{lang}.png"
        for shot in SHOT_ICONS
        for theme in ("light", "dark")
        for lang in {row[2] for row in LOCALES}
    )
    for name in required:
        path = assets / name
        if not path.is_file() or not path.stat().st_size:
            raise SystemExit(f"Missing website asset: {path}")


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
        if [shot["id"] for shot in data["shots"]] != list(SHOT_ICONS):
            raise SystemExit(f"Unexpected screenshot IDs or order in `{code}`")
        if (len(data["features"]) != len(FEATURE_ICONS)
                or len(data["downloads"]) != len(PLATFORM_ASSETS)):
            raise SystemExit(f"Feature or platform icon count mismatch in `{code}`")
        for list_key in ("shots", "features", "workflow_steps", "downloads", "faqs"):
            if len(data[list_key]) != len(baseline[list_key]):
                raise SystemExit(
                    f"Locale `{code}` list `{list_key}` length {len(data[list_key])} != {len(baseline[list_key])}"
                )
    return catalogs


def esc(text: str) -> str:
    return html.escape(text, quote=True)


def asset_url(name: str) -> str:
    """Keep returning visitors' scripts and styles in sync with the HTML."""
    contents = (SITE_DIR / "assets" / name).read_bytes()
    return f"assets/{name}?v={hashlib.sha256(contents).hexdigest()[:12]}"


def timing_rows(download_label: str) -> str:
    # GET /v1/orders/48210, the selected request in the native demo (src/demo.rs).
    stages = [("DNS", 3.1), ("TCP", 14.5), ("TLS", 22.0), ("TTFB", 48.3), (download_label, 4.1)]
    total = sum(ms for _, ms in stages)
    rows = []
    elapsed = 0.0
    for name, ms in stages:
        rows.append(
            f'<div style="--start:{elapsed / total:.5f};--span:{ms / total:.5f}">'
            f'<dt>{esc(name)}</dt><dd>{ms:g} ms</dd></div>'
        )
        elapsed += ms
    return "\n            ".join(rows)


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
    sprite = (SITE_DIR / "assets" / "icons.svg").read_text(encoding="utf-8")

    def icon(name: str) -> str:
        if f'<symbol id="{name}"' not in sprite:
            raise SystemExit(f"Unknown website icon: {name}")
        return (
            f'<svg class="icon" aria-hidden="true">'
            f'<use href="{root_prefix}assets/icons.svg#{name}"></use></svg>'
        )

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

    shot_buttons = "\n            ".join(
        f'<button type="button" data-shot="{esc(s["id"])}" '
        f'data-caption="{esc(s["caption"])}" title="{esc(s["label"])}" '
        f'aria-pressed="{"true" if i == 0 else "false"}">'
        f'{icon(SHOT_ICONS[s["id"]])}<span>{esc(s["label"])}</span></button>'
        for i, s in enumerate(data["shots"])
    )

    feature_list = "\n          ".join(
        f'<li>{icon(FEATURE_ICONS[i])}<div><h3>{esc(f["title"])}</h3>'
        f'<p>{esc(f["desc"])}</p></div></li>'
        for i, f in enumerate(data["features"])
    )

    workflow_steps = "\n          ".join(
        f"<li>{esc(step)}</li>" for step in data["workflow_steps"]
    )

    download_rows = "\n          ".join(
        f'<li><a href="{DOWNLOAD_URL}/JetMan-{RELEASE_TAG}-{suffix}">'
        f'{icon(platform_icon)}'
        f'<span><strong>{esc(row["platform"])}</strong><small>{esc(row["detail"])}</small></span>'
        f'<code>{esc(row["arch"])}</code>'
        f'<span class="release">{esc(data["nav_download"])}{icon("download-simple")}</span>'
        f'</a></li>'
        for row, (platform_icon, suffix) in zip(data["downloads"], PLATFORM_ASSETS)
    )

    faq_items = "\n          ".join(
        f'<details><summary>{esc(item["q"])}{icon("plus")}</summary>'
        f'<p>{esc(item["a"])}</p></details>'
        for item in data["faqs"]
    )

    replacements = {
        "lang": code,
        "root": root_prefix,
        "preferences_js": asset_url("preferences.js"),
        "site_css": asset_url("site.css"),
        "site_js": asset_url("site.js"),
        "canonical_root": CANONICAL_ROOT,
        "canonical_url": canonical_url,
        "shot_lang": shot_lang,
        "native_name": esc(native_name),
        "hreflangs": hreflangs,
        "language_options": language_options,
        "shot_buttons": shot_buttons,
        "initial_label": esc(data["shots"][0]["label"]),
        "initial_caption": esc(data["shots"][0]["caption"]),
        "feature_list": feature_list,
        "timing_rows": timing_rows(data["timing_download"]),
        "workflow_steps": workflow_steps,
        "release_tag": RELEASE_TAG,
        "release_url": f"{RELEASES_URL}/tag/{RELEASE_TAG}",
        "checksums_url": f"{DOWNLOAD_URL}/SHA256SUMS.txt",
        "download_rows": download_rows,
        "faq_items": faq_items,
    }
    for key, value in data.items():
        if isinstance(value, str):
            replacements[key] = esc(value)

    out = re.sub(r"{{icon:([a-z-]+)}}", lambda match: icon(match[1]), template)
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
    check_assets()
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
