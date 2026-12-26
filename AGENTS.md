# AGENTS.md — mscsploit notes

## What this project does

`mscsploit` downloads course files (lectures, labs, summaries) from **msc-mu.com** (MSC-MU, faculty of medicine at Mutah University). It is a CLI tool written in Python.

## Current state of the target site (important)

msc-mu.com **migrated from server-rendered HTML to a React SPA**. The homepage is now just:

```html
<div id="root"></div>
<script src="/assets/index-BzgGFJst.js"></script>
```

All course data is served by a JSON API, not by scrapeable HTML.

### API endpoints discovered (from the JS bundle and live calls)

| Endpoint | Method | Returns |
|---|---|---|
| `/api/levels` | GET | List of levels: `[{ id, name, slug, courseCount }]` |
| `/api/levels/{id}/courses` | GET | List of courses in a level: `[{ id, levelId, name, fileCount }]` |
| `/api/courses/{id}/detail` | GET | `{ course, sections[{ id, courseId, parentId, name, sortOrder }], files[{ id, courseId, sectionId, name, url, type, size, sortOrder }] }` |
| `/api/files/{id}/download` | GET | File download (not needed; files expose a direct CDN `url`) |

- Files download from their direct CDN `url` (e.g. `https://files.msc-mu.com/Proteins_1_ba359b.pdf`).
- Level/course IDs have changed from the old hardcoded values (the old code used `/level/16`, `/level/15`, etc.; the API uses numeric ids like 14, 68, etc.).
- Sections form a tree via `parentId` (root sections have `parentId: null`). Files belong to a `sectionId`.

### Response shape example (course 68, Biochemistry)

```json
{
  "course": { "id": 68, "name": "Biochemistry", ... },
  "sections": [
    { "id": 1648, "name": "Lectures", "parentId": null },
    { "id": 1705, "name": "Lec 8- Proteins 1", "parentId": 1648 }
  ],
  "files": [
    { "id": 7340, "name": "Proteins 1", "sectionId": 1705,
      "url": "https://files.msc-mu.com/Proteins_1_ba359b.pdf",
      "type": "pdf", "size": "587.0 KB" }
  ]
}
```

## How `main.py` works now (rewritten 2026-12-26)

1. `choose_level()` → `GET /api/levels`, picks a level (CLI `-t`/id or interactive).
2. `choose_course()` → `GET /api/levels/{id}/courses`, picks a course (CLI `-c`/id or interactive).
3. `get_course_detail()` → `GET /api/courses/{id}/detail` returns sections + files.
4. Files are filtered by extension (`pdf`, `ppt`, `doc`, `docx`, `pptx`). The API `name`
   omits the extension, so it is restored from the file's `type` field (falling back to the
   CDN `url` extension) before saving.
5. Each file is placed under `<folder>/<course>/<section breadcrumb>/` where the breadcrumb is walked up via `parentId` (root → leaf).
6. Downloads run in a `ThreadPoolExecutor` (8 workers) with per-file tqdm bars + an overall bar.
7. Existing files are skipped; failed downloads are removed and reported.

## Known issues / tech debt (pre-existing, partially fixed)

- Hardcoded default folder `~/dox/med` (probably a typo; override with `-f`/`-d`).
- `FakeUserAgent` was removed (it did network I/O at import time); now uses a static UA.
- Interactive input loops recursively on bad input (could hit recursion limit with persistent junk input).
- Terminal cursor hide/show uses ANSI codes; assumes a POSIX-capable terminal.
- `input(...)` at the end was removed so the script can run unattended.

## How to run

```bash
cd /home/anonymous/git/mscsploit
pip install -r requirements.txt   # requests, tqdm
python3 ./main.py
```

Non-interactive example:

```bash
python3 ./main.py -t 14 -c 68 -d
```

## Files in repo

- `main.py` — the scraper (single file).
- `requirements.txt` — `beautifulsoup4`, `requests`, `tqdm`, `fake_useragent` (beautifulsoup4/fake_useragent no longer used but left for compat).
- `README.md` — install instructions (updated to reference `main.py`).
- `.gitignore` — `__pycache__`.

## Testing notes

Verified against the live site:
- `/api/levels` returns 8 levels.
- `/api/levels/14/courses` returns 15 courses.
- `/api/courses/68/detail` returns 49 sections, 70 files (all pdfs).
- Threaded download of 5 sample files succeeded; files landed in correct section subdirectories; counter was accurate.

## Rust desktop port (`./rust-app`)

A native eframe/egui port of the script lives in `./rust-app`. It keeps the download logic in a testable `core` module and drives it from a dark egui window via channels (blocking work runs off the UI thread). The GUI is fully interactive — no CLI flags, no terminal, no text fields for IDs. The user picks a level from a list, then picks a course from a list, then downloads.

Files:
- `Cargo.toml` — deps: `eframe`, `egui`, `reqwest` (blocking), `serde`, `serde_json`, `clap`, `rfd` (native folder picker).
- `src/core.rs`: testable core (API client, selection, sanitization, threaded download). Contains 6 unit tests.
- `src/main.rs`: egui front end — dark visuals by default, interactive level/course lists with compact cards, Arabic-capable font loading (system font fallback), folder picker, download button, live progress, and a scrollable output/error log.

GUI flow:
1. App starts → fetches levels from `GET /api/levels` → displays level cards.
2. User clicks a level → fetches courses from `GET /api/levels/{id}/courses` → displays course cards (archived courses greyed out).
3. User clicks a course → fetches details from `GET /api/courses/{id}/detail` → shows file/section counts, folder picker, Download button.
4. User clicks Download → threaded download (8 workers) with live progress → files saved under `<folder>/<course>/<section breadcrumb>/`.

Fixes applied:
- **Arabic text**: `setup_fonts()` loads a system font with Arabic glyphs (Noto Arabic, DejaVu Sans, Liberation Sans, Arial, Tahoma fallbacks) so Arabic level/course names render correctly instead of as tofu boxes.
- **Compact cards**: Level buttons reduced to `150×48` px, course buttons to `180×44` px, with non-bold text for a cleaner list look.

Commands (run from `./rust-app`):
```
cargo check   # type-check (clean)
cargo test    # run core unit tests (no network, 6 tests pass)
cargo run     # launch the native window (requires a display)
```

Notes:
- Interactive `input()` prompts from the Python script are replaced by GUI lists and a folder picker.
- The API `name` omits the extension; it is restored from each file's `type` field before saving, matching the fixed Python behavior.
- `cargo run` opens a native OS window (no Electron/Tauri/webview).
