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
