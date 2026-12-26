#!/usr/bin/python3
import argparse
import datetime
import os
import re
import sys
import threading
from concurrent.futures import ThreadPoolExecutor, as_completed

import requests
from tqdm import tqdm

API_BASE = "https://msc-mu.com/api"
HEADERS = {
    "User-Agent": "mscsploit/1.0 (+https://msc-mu.com)",
    "Accept-Encoding": "identity",
}
DECOR = ' \033[34;1m::\033[0m '
# Keep the original supported set, plus the common office formats the site now uses.
EXTENSIONS = {"pdf", "ppt", "doc", "docx", "pptx"}
FOLDER = os.path.expanduser("~/dox/med")

REQUEST_TIMEOUT = 30


def die(message):
    print(DECOR + message)
    sys.exit(1)


class Scraper:
    def __init__(self, args):
        self.args = args
        self.session = requests.Session()
        self.session.headers.update(HEADERS)
        self.downloaded_count = 0
        self.lock = threading.Lock()

    # ------------------------------------------------------------------ API ---
    def api_get(self, path):
        url = f"{API_BASE}{path}"
        r = self.session.get(url, timeout=REQUEST_TIMEOUT)
        try:
            r.raise_for_status()
        except requests.HTTPError as e:
            die(f"API request failed {url}: {e}")
        return r.json()

    def get_levels(self):
        return self.api_get("/levels")

    def get_courses(self, level_id):
        return self.api_get(f"/levels/{level_id}/courses")

    def get_course_detail(self, course_id):
        return self.api_get(f"/courses/{course_id}/detail")

    # ------------------------------------------------------------------ UI --
    def choose_level(self):
        levels = self.get_levels()
        if not levels:
            die("No levels found on the server.")

        if self.args.category is not None:
            matches = [l for l in levels if str(l.get("id")) == str(self.args.category)]
            if not matches:
                die(f"No level with id {self.args.category}.")
            level = matches[0]
            print(DECOR + f"Searching {level['name']}'s level...")
            return level

        print("\n")
        for level in levels:
            print(f"{level['id']}) {level['name']}")
        selected = input("\n" + DECOR + "Choose a level.\n\n>> ")
        try:
            selected = int(selected)
        except ValueError:
            print(DECOR + "Invalid input\n")
            return self.choose_level()
        for level in levels:
            if level["id"] == selected:
                print(DECOR + f"Searching {level['name']}'s level...\n")
                return level
        print(DECOR + "Invalid input\n")
        return self.choose_level()

    def choose_course(self, courses):
        if not courses:
            die("No courses found in this level.")

        if self.args.course is not None:
            matches = [c for c in courses if str(c.get("id")) == str(self.args.course)]
            if not matches:
                die(f"No course with id {self.args.course}.")
            course = matches[0]
            print(DECOR + f"Alright, {course['name']}")
            return course

        for course in courses:
            print(f"{course['id']}) {course['name']}")
        selected = input("\n" + DECOR + "Which course would you like to download?\n\n>> ")
        try:
            selected = int(selected)
        except ValueError:
            print(DECOR + "Invalid input\n")
            return self.choose_course(courses)
        for course in courses:
            if course["id"] == selected:
                print(DECOR + f"Alright, {course['name']}")
                return course
        print(DECOR + "Invalid input\n")
        return self.choose_course(courses)

    def choose_folder(self):
        folder = FOLDER
        if self.args.folder or self.args.default_folder:
            if not self.args.default_folder:
                folder = self.args.folder
            if "~" in folder:
                folder = os.path.expanduser(folder)
            if not folder.endswith(os.path.sep):
                folder += os.path.sep
            if os.path.isdir(folder):
                return folder
            die(f"Folder not found: {folder}")
        else:
            answer = input(DECOR + f"Your default destination is {folder}\n" + DECOR + " Keep that (Y/n): ")
            if answer.lower() in ("n", "no"):
                while True:
                    selected_folder = input("\n" + DECOR + "Enter the folder you want to save material in.\n\n>> ")
                    if not selected_folder.endswith(os.path.sep):
                        selected_folder += os.path.sep
                    selected_folder = os.path.expanduser(selected_folder)
                    if os.path.isdir(selected_folder):
                        return selected_folder
                    print(DECOR + "Folder not found! ", end="")
            if not folder.endswith(os.path.sep):
                folder += os.path.sep
        return folder

    # ---------------------------------------------------- section tree utils --
    @staticmethod
    def section_breadcrumbs(section, by_id):
        """Walk from a section up to the root, returning names root->section."""
        parts = []
        cur = section
        while cur is not None:
            parts.append(cur.get("name", "Untitled"))
            pid = cur.get("parentId")
            cur = by_id.get(pid) if pid is not None else None
        parts.reverse()
        return parts

    @staticmethod
    def safe_name(name):
        return re.sub(r'[\/:*?"<>|]', "_", name or "Untitled")

    def file_matches(self, file_obj):
        name = file_obj.get("name", "")
        ext = os.path.splitext(name)[1].lower().lstrip(".")
        ftype = (file_obj.get("type") or "").lower()
        return ext in EXTENSIONS or ftype in EXTENSIONS

    # ------------------------------------------------------------------ DL --
    def _download_single_file(self, data):
        file_obj, rel_path, folder = data
        name = file_obj.get("name") or "file"
        url = file_obj.get("url")
        ftype = (file_obj.get("type") or "").lower()
        # The API `name` omits the file extension; restore it from `type`.
        if ftype and not name.lower().endswith("." + ftype):
            name = f"{name}.{ftype}"
        elif not os.path.splitext(name)[1]:
            # fallback: guess extension from the download url
            url_ext = os.path.splitext(url)[1] if url else ""
            if url_ext:
                name = f"{name}{url_ext}"
        safe = self.safe_name(name)
        if not url:
            tqdm.write(f"Skipping {safe}: no download url")
            return

        full_path = os.path.join(folder, rel_path)
        file_location = os.path.join(full_path, safe)

        if os.path.isfile(file_location):
            return  # skip existing

        try:
            os.makedirs(full_path, exist_ok=True)
            with self.session.get(url, headers=HEADERS, timeout=REQUEST_TIMEOUT, stream=True) as r:
                r.raise_for_status()
                total_size = int(r.headers.get("content-length", 0))
                with tqdm(
                    total=total_size,
                    unit="B",
                    unit_scale=True,
                    desc=f"{safe:14.14}",
                    leave=False,
                    ascii="-#",
                    ncols=86,
                ) as bar:
                    with open(file_location, "wb") as f:
                        for chunk in r.iter_content(chunk_size=128 * 1024):
                            if not chunk:
                                continue
                            f.write(chunk)
                            bar.update(len(chunk))
            with self.lock:
                self.downloaded_count += 1
        except Exception as e:
            tqdm.write(f"Error on {safe}: {e}")
            try:
                if os.path.exists(file_location):
                    os.remove(file_location)
            except OSError:
                pass

    def download_files(self, files, sections, folder):
        by_id = {s["id"]: s for s in sections}
        tasks = []
        for file_obj in files:
            if not self.file_matches(file_obj):
                continue
            section_id = file_obj.get("sectionId")
            if section_id is not None and section_id in by_id:
                parts = self.section_breadcrumbs(by_id[section_id], by_id)
                rel_path = "/".join(self.safe_name(p) for p in parts)
            else:
                rel_path = ""
            tasks.append((file_obj, rel_path, folder))

        if not tasks:
            print(DECOR + "No matching files to download.")
            return

        print(DECOR + "Starting threaded download...")
        executor = ThreadPoolExecutor(max_workers=8)
        futures = [executor.submit(self._download_single_file, t) for t in tasks]

        try:
            with tqdm(total=len(tasks), desc="Total Progress", position=0, ncols=86, ascii="-#") as overall:
                for _ in as_completed(futures):
                    overall.update(1)
        except KeyboardInterrupt:
            print("\n" + DECOR + "Stopping threads...")
            executor.shutdown(wait=False)
            raise
        finally:
            executor.shutdown(wait=True, cancel_futures=True)


def main():
    start = datetime.datetime.now()
    args = get_args()
    scraper = Scraper(args)

    try:
        folder = scraper.choose_folder()
        print(DECOR + f"Choosen folder: {folder}")

        level = scraper.choose_level()
        courses = scraper.get_courses(level["id"])
        course = scraper.choose_course(courses)

        folder = os.path.join(folder, scraper.safe_name(course["name"]))
        print(DECOR + "Requesting course details...")
        detail = scraper.get_course_detail(course["id"])
        sections = detail.get("sections", []) or []
        files = detail.get("files", []) or []

        print(DECOR + f"I'll download {', '.join(sorted(EXTENSIONS))} files.")
        print(DECOR + f"Found {len(files)} file(s) across {len(sections)} section(s).")

        # hide cursor
        print("\033[?25l", end="", flush=True)
        try:
            scraper.download_files(files, sections, folder)
        finally:
            # unhide cursor
            print("\033[?25h", end="", flush=True)

        print("\n\n" + DECOR + "Done...")
        print(DECOR + f"Downloaded {scraper.downloaded_count} file(s).")
        print(DECOR + "Goodbye!")
        finish = datetime.datetime.now() - start
        print(DECOR + f"Time it took: {finish}")
    except KeyboardInterrupt:
        print("\n" + DECOR + "Interrupted.")
        print(DECOR + f"Downloaded {scraper.downloaded_count} file(s).")
        print(DECOR + "Good bye!")
        print("\033[?25h", end="", flush=True)


def get_args():
    parser = argparse.ArgumentParser(
        description="Download course files from msc-mu.com"
    )
    parser.add_argument(
        "-t", "--category", type=int, metavar="", help="level id to download"
    )
    parser.add_argument(
        "-c", "--course", type=int, metavar="", help="course id to download"
    )
    parser.add_argument(
        "-f", "--folder", type=str, metavar="", help="destination folder"
    )
    parser.add_argument(
        "-d", "--default-folder", action="store_true", help="use default folder"
    )
    parser.add_argument(
        "-v", "--verbose", action="store_true", help="increase verbosity"
    )
    return parser.parse_args()


if __name__ == "__main__":
    print(''' ███╗   ███╗███████╗ ██████╗███████╗██████╗ ██╗      ██████╗ ██╗████████╗
 ████╗ ███║██╔════╝██╔════╝██╔════╝██╔══██╗██║     ██╔═══██╗██║╚══██╔══╝
 ██╔████╔██║███████╗██║     ███████╗██╔══██╗██║     ██║   ██║██║   ██║
 ██║╚██╔╝██║╚════██║██║     ╚════██║██╔═══╝ ██║     ██║   ██║██║   ██║
 ██║ ╚═╝ ██║███████║╚█████╗███████║██║     ██║     ╚█████╔╝██║   ██║
 ╚═╝     ╚═╝╚══════╝ ╚═════╝╚═════╝╚═╝     ╚═╝     ╚═╝   ╚═╝''')
    try:
        main()
    except KeyboardInterrupt:
        print("\n" + DECOR + "KeyboardInterrupt")
        print("\033[?25h", end="", flush=True)
        sys.exit(0)
