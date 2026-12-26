//! Core download logic for mscsploit.
//
// This module preserves the CLI behavior, arguments, file I/O, and error
// handling of the original Python script in a form that is testable without a
// GUI. All interactive values are supplied explicitly (no stdin), so the logic
// can be driven by unit tests or by the egui front end.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use clap::Parser;
use reqwest::blocking::Client;
use serde::Deserialize;

pub const API_BASE: &str = "https://www.msc-mu.com/api";
pub const EXTENSIONS: &[&str] = &["pdf", "ppt", "doc", "docx", "pptx"];
#[allow(dead_code)]
pub const DEFAULT_FOLDER: &str = "~/dox/med";
pub const REQUEST_TIMEOUT: u64 = 30;

/// Mirrors the original argparse flags (`-t`, `-c`, `-f`, `-d`, `-v`).
#[derive(Debug, Clone, Parser)]
#[command(name = "mscsploit")]
#[allow(dead_code)]
pub struct Args {
    #[arg(
        short = 't',
        long = "category",
        value_name = "LEVEL_ID",
        help = "level id to download"
    )]
    pub category: Option<i64>,
    #[arg(
        short = 'c',
        long = "course",
        value_name = "COURSE_ID",
        help = "course id to download"
    )]
    pub course: Option<i64>,
    #[arg(
        short = 'f',
        long = "folder",
        value_name = "FOLDER",
        help = "destination folder"
    )]
    pub folder: Option<String>,
    #[arg(
        short = 'd',
        long = "default-folder",
        help = "use default folder"
    )]
    pub default_folder: bool,
    #[arg(short = 'v', long = "verbose", help = "increase verbosity")]
    pub verbose: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct Level {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "iconUrl", default)]
    pub icon_url: Option<String>,
    #[serde(rename = "externalUrl", default)]
    pub external_url: Option<String>,
    #[serde(rename = "courseCount")]
    pub course_count: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct Course {
    pub id: i64,
    #[serde(rename = "levelId")]
    pub level_id: i64,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "iconUrl", default)]
    pub icon_url: Option<String>,
    #[serde(rename = "fileCount")]
    pub file_count: Option<i64>,
    #[serde(rename = "isArchived")]
    pub is_archived: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct Section {
    pub id: i64,
    #[serde(rename = "courseId")]
    pub course_id: i64,
    #[serde(rename = "parentId")]
    pub parent_id: Option<i64>,
    pub name: String,
    #[serde(rename = "sortOrder")]
    pub sort_order: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct File {
    pub id: i64,
    #[serde(rename = "courseId")]
    pub course_id: i64,
    #[serde(rename = "sectionId")]
    pub section_id: Option<i64>,
    pub name: String,
    pub url: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub size: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct CourseDetail {
    pub course: Course,
    pub sections: Vec<Section>,
    pub files: Vec<File>,
}

/// Messages sent from the core worker to the UI / test harness.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum UiMsg {
    Status(String),
    Log(String),
    Progress {
        done: usize,
        total: usize,
        downloaded: usize,
        skipped: usize,
        failed: usize,
        current: String,
    },
    Done {
        downloaded: usize,
        skipped: usize,
        failed: usize,
        elapsed: Duration,
    },
    #[allow(dead_code)]
    Error(String),
}

fn emit(tx: &mpsc::Sender<UiMsg>, msg: UiMsg) {
    let _ = tx.send(msg);
}

#[allow(dead_code)]
fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix('~') {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}{rest}");
        }
    }
    path.to_string()
}

#[derive(Clone)]
#[allow(dead_code)]
pub struct Scraper {
    pub args: Args,
    pub client: Client,
    pub downloaded_count: Arc<AtomicUsize>,
}

impl Scraper {
    pub fn new(args: Args) -> Result<Self, String> {
        let client = Client::builder()
            .timeout(Duration::from_secs(REQUEST_TIMEOUT))
            .user_agent("mscsploit/1.0 (+https://msc-mu.com)")
            .build()
            .map_err(|e| format!("failed to build HTTP client: {e}"))?;
        Ok(Self {
            args,
            client,
            downloaded_count: Arc::new(AtomicUsize::new(0)),
        })
    }

    fn api_get_json(&self, path: &str) -> Result<serde_json::Value, String> {
        let url = format!("{API_BASE}{path}");
        let resp = self
            .client
            .get(&url)
            .send()
            .map_err(|e| format!("API request failed {url}: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("API request failed {url}: HTTP {}", resp.status()));
        }
        let text = resp
            .text()
            .map_err(|e| format!("failed to read body from {url}: {e}"))?;
        serde_json::from_str(&text)
            .map_err(|e| format!("failed to parse JSON from {url}: {e}"))
    }

    pub fn get_levels(&self) -> Result<Vec<Level>, String> {
        let v = self.api_get_json("/levels")?;
        serde_json::from_value(v).map_err(|e| format!("failed to parse levels: {e}"))
    }

    pub fn get_courses(&self, level_id: i64) -> Result<Vec<Course>, String> {
        let v = self.api_get_json(&format!("/levels/{level_id}/courses"))?;
        serde_json::from_value(v).map_err(|e| format!("failed to parse courses: {e}"))
    }

    pub fn get_course_detail(&self, course_id: i64) -> Result<CourseDetail, String> {
        let v = self.api_get_json(&format!("/courses/{course_id}/detail"))?;
        serde_json::from_value(v).map_err(|e| format!("failed to parse course detail: {e}"))
    }

    // Value-based selection (testable; no stdin). The GUI supplies the ids.
    #[allow(dead_code)]
    pub fn choose_level_value(&self, levels: &[Level], selected_id: Option<i64>) -> Result<Level, String> {
        if levels.is_empty() {
            return Err("No levels found on the server.".to_string());
        }
        match selected_id {
            Some(id) => levels
                .iter()
                .find(|l| l.id == id)
                .cloned()
                .ok_or_else(|| format!("No level with id {id}.")),
            None => Err("No level selected. Provide a level id.".to_string()),
        }
    }

    #[allow(dead_code)]
    pub fn choose_course_value(&self, courses: &[Course], selected_id: Option<i64>) -> Result<Course, String> {
        if courses.is_empty() {
            return Err("No courses found in this level.".to_string());
        }
        match selected_id {
            Some(id) => courses
                .iter()
                .find(|c| c.id == id)
                .cloned()
                .ok_or_else(|| format!("No course with id {id}.")),
            None => Err("No course selected. Provide a course id.".to_string()),
        }
    }

    #[allow(dead_code)]
    pub fn choose_folder_value(&self) -> Result<std::path::PathBuf, String> {
        let folder = if self.args.default_folder {
            None
        } else {
            self.args.folder.clone()
        };
        let folder = match folder {
            Some(f) if !f.is_empty() => f,
            _ => DEFAULT_FOLDER.to_string(),
        };
        let folder = expand_tilde(&folder);
        let folder = if folder.ends_with(std::path::MAIN_SEPARATOR) {
            folder
        } else {
            format!("{folder}{}", std::path::MAIN_SEPARATOR)
        };
        let path = std::path::PathBuf::from(folder);
        if path.is_dir() {
            Ok(path)
        } else {
            Err(format!("Folder not found: {}", path.display()))
        }
    }

    pub fn section_breadcrumbs(section: &Section, by_id: &HashMap<i64, &Section>) -> Vec<String> {
        let mut parts = Vec::new();
        let mut cur = section;
        loop {
            parts.push(cur.name.clone());
            match cur.parent_id {
                Some(pid) => {
                    if let Some(parent) = by_id.get(&pid) {
                        cur = parent;
                    } else {
                        break;
                    }
                }
                None => break,
            }
        }
        parts.reverse();
        parts
    }

    pub fn section_root_id(section_id: i64, by_id: &HashMap<i64, &Section>) -> i64 {
        let mut cur_id = section_id;
        let mut visited = 0usize;
        while let Some(sec) = by_id.get(&cur_id) {
            visited += 1;
            if visited > 64 {
                break;
            }
            match sec.parent_id {
                Some(pid) if by_id.contains_key(&pid) => cur_id = pid,
                _ => break,
            }
        }
        cur_id
    }

    /// Parse human-readable size strings like `"587.0 KB"` or `"1.4 MB"` into bytes.
    pub fn parse_size_bytes(size: &str) -> Option<u64> {
        let parts: Vec<&str> = size.split_whitespace().collect();
        if parts.len() != 2 {
            return None;
        }
        let val: f64 = parts[0].parse().ok()?;
        let mult: f64 = match parts[1].to_ascii_uppercase().as_str() {
            "B" => 1.0,
            "KB" => 1024.0,
            "MB" => 1024.0 * 1024.0,
            "GB" => 1024.0 * 1024.0 * 1024.0,
            _ => return None,
        };
        if val < 0.0 || !val.is_finite() {
            return None;
        }
        Some((val * mult) as u64)
    }

    pub fn format_bytes(bytes: u64) -> String {
        const KB: f64 = 1024.0;
        const MB: f64 = KB * 1024.0;
        const GB: f64 = MB * 1024.0;
        let b = bytes as f64;
        if b >= GB {
            format!("{:.2} GB", b / GB)
        } else if b >= MB {
            format!("{:.1} MB", b / MB)
        } else if b >= KB {
            format!("{:.0} KB", b / KB)
        } else {
            format!("{bytes} B")
        }
    }

    pub fn safe_name(name: &str) -> String {
        let name = name.trim();
        if name.is_empty() {
            return "Untitled".to_string();
        }
        name.chars()
            .map(|c| match c {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                _ => c,
            })
            .collect()
    }

    /// The API `name` omits the file extension; restore it from `type`.
    pub fn file_display_name(file: &File) -> String {
        let mut name = file.name.clone();
        if !name.is_empty() && Path::new(&name).extension().is_none() {
            let t = file.r#type.trim();
            if !t.is_empty() && !name.ends_with(&format!(".{t}")) {
                name = format!("{name}.{t}");
            }
        }
        name
    }

    pub fn file_matches(file: &File) -> bool {
        let ext = Path::new(&file.name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let ftype = file.r#type.to_lowercase();
        EXTENSIONS
            .iter()
            .any(|e| ext.as_str() == *e || ftype == *e)
    }

    fn emit_progress(
        tx: &mpsc::Sender<UiMsg>,
        downloaded: &AtomicUsize,
        skipped: &AtomicUsize,
        failed: &AtomicUsize,
        total: usize,
        current: &str,
    ) {
        let dl = downloaded.load(Ordering::SeqCst);
        let sk = skipped.load(Ordering::SeqCst);
        let fl = failed.load(Ordering::SeqCst);
        let done = dl + sk + fl;
        emit(
            tx,
            UiMsg::Progress {
                done,
                total,
                downloaded: dl,
                skipped: sk,
                failed: fl,
                current: current.to_string(),
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn download_one(
        &self,
        file: &File,
        rel_path: &str,
        folder: &Path,
        tx: &mpsc::Sender<UiMsg>,
        total: usize,
        skipped: &AtomicUsize,
        failed: &AtomicUsize,
    ) {
        let name = Self::file_display_name(file);
        let safe = Self::safe_name(&name);
        let url = &file.url;
        let full_path = folder.join(rel_path);
        let file_location = full_path.join(&safe);

        if file_location.is_file() {
            skipped.fetch_add(1, Ordering::SeqCst);
            emit(tx, UiMsg::Log(format!("Skipped (exists): {safe}")));
            Self::emit_progress(tx, &self.downloaded_count, skipped, failed, total, &safe);
            return;
        }

        let result = (|| -> Result<(), String> {
            fs::create_dir_all(&full_path).map_err(|e| format!("create dir failed: {e}"))?;
            let mut resp = self
                .client
                .get(url)
                .send()
                .map_err(|e| format!("request failed: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status()));
            }
            let mut out =
                fs::File::create(&file_location).map_err(|e| format!("create file failed: {e}"))?;
            let mut buf = [0u8; 128 * 1024];
            loop {
                let n = resp.read(&mut buf).map_err(|e| format!("read failed: {e}"))?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])
                    .map_err(|e| format!("write failed: {e}"))?;
            }
            Ok(())
        })();

        match result {
            Ok(()) => {
                self.downloaded_count.fetch_add(1, Ordering::SeqCst);
                emit(tx, UiMsg::Log(format!("Downloaded: {safe}")));
            }
            Err(e) => {
                failed.fetch_add(1, Ordering::SeqCst);
                emit(tx, UiMsg::Log(format!("Failed: {safe} — {e}")));
                let _ = fs::remove_file(&file_location);
            }
        }
        Self::emit_progress(tx, &self.downloaded_count, skipped, failed, total, &safe);
    }

    pub fn download_files(
        &self,
        files: &[File],
        sections: &[Section],
        folder: &Path,
        tx: &mpsc::Sender<UiMsg>,
    ) -> Result<(usize, usize, usize), String> {
        self.downloaded_count.store(0, Ordering::SeqCst);
        let skipped = Arc::new(AtomicUsize::new(0));
        let failed = Arc::new(AtomicUsize::new(0));

        let by_id: HashMap<i64, &Section> = sections.iter().map(|s| (s.id, s)).collect();
        let mut tasks: Vec<(File, String)> = Vec::new();
        for file in files {
            if !Self::file_matches(file) {
                continue;
            }
            let rel_path = match file.section_id {
                Some(sid) => match by_id.get(&sid) {
                    Some(section) => Self::section_breadcrumbs(section, &by_id)
                        .iter()
                        .map(|p| Self::safe_name(p))
                        .collect::<Vec<_>>()
                        .join("/"),
                    None => String::new(),
                },
                None => String::new(),
            };
            tasks.push((file.clone(), rel_path));
        }

        if tasks.is_empty() {
            emit(tx, UiMsg::Log("No matching files to download.".to_string()));
            return Ok((0, 0, 0));
        }

        let total = tasks.len();
        emit(
            tx,
            UiMsg::Progress {
                done: 0,
                total,
                downloaded: 0,
                skipped: 0,
                failed: 0,
                current: "Starting…".to_string(),
            },
        );

        let tasks = Arc::new(tasks);
        let next_index = Arc::new(Mutex::new(0usize));
        let worker_count = 8.min(total);

        thread::scope(|s| {
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                let tasks = Arc::clone(&tasks);
                let next_index = Arc::clone(&next_index);
                let tx = tx.clone();
                let scraper = self.clone();
                let skipped = Arc::clone(&skipped);
                let failed = Arc::clone(&failed);
                handles.push(s.spawn(move || loop {
                    let idx = {
                        let mut gi = next_index.lock().unwrap();
                        if *gi >= tasks.len() {
                            break;
                        }
                        let i = *gi;
                        *gi += 1;
                        i
                    };
                    let (file, rel_path) = &tasks[idx];
                    scraper.download_one(file, rel_path, folder, &tx, total, &skipped, &failed);
                }));
            }
            for h in handles {
                h.join()
                    .map_err(|e| format!("worker thread panicked: {e:?}"))?;
            }
            Ok::<(), String>(())
        })?;

        Ok((
            self.downloaded_count.load(Ordering::SeqCst),
            skipped.load(Ordering::SeqCst),
            failed.load(Ordering::SeqCst),
        ))
    }
}

/// Top-level flow mirroring the original `main()`.
#[allow(dead_code)]
pub fn run(args: Args, tx: &mpsc::Sender<UiMsg>) -> Result<(), String> {
    let start = Instant::now();
    let scraper = Scraper::new(args.clone())?;

    emit(tx, UiMsg::Status("Choosing folder...".to_string()));
    let folder = scraper.choose_folder_value()?;
    emit(tx, UiMsg::Log(format!("Choosen folder: {}", folder.display())));

    emit(tx, UiMsg::Status("Fetching levels...".to_string()));
    let levels = scraper.get_levels()?;
    let level = scraper.choose_level_value(&levels, scraper.args.category)?;
    emit(tx, UiMsg::Log(format!("Searching {}'s level...", level.name)));

    emit(tx, UiMsg::Status("Fetching courses...".to_string()));
    let courses = scraper.get_courses(level.id)?;
    let course = scraper.choose_course_value(&courses, scraper.args.course)?;
    emit(tx, UiMsg::Log(format!("Alright, {}", course.name)));

    let course_folder = folder.join(Scraper::safe_name(&course.name));
    emit(tx, UiMsg::Status("Requesting course details...".to_string()));
    let detail = scraper.get_course_detail(course.id)?;
    let sections = detail.sections;
    let files = detail.files;

    emit(tx, UiMsg::Log(format!(
        "Found {} file(s) across {} section(s).",
        files.len(),
        sections.len()
    )));

    let (downloaded, skipped, failed) =
        scraper.download_files(&files, &sections, &course_folder, tx)?;

    let elapsed = start.elapsed();
    emit(tx, UiMsg::Log("Done...".to_string()));
    emit(tx, UiMsg::Log(format!("Downloaded {downloaded} file(s), skipped {skipped}, failed {failed}.")));
    emit(tx, UiMsg::Log("Goodbye!".to_string()));
    emit(tx, UiMsg::Log(format!("Time it took: {elapsed:?}")));
    emit(
        tx,
        UiMsg::Done {
            downloaded,
            skipped,
            failed,
            elapsed,
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(id: i64, name: &str, parent: Option<i64>) -> Section {
        Section {
            id,
            course_id: 1,
            parent_id: parent,
            name: name.to_string(),
            sort_order: 0,
        }
    }

    #[test]
    fn safe_name_sanitizes_invalid_chars() {
        let dirty = "a/b:c*?\"<>|";
        let clean = Scraper::safe_name(dirty);
        assert!(!clean.chars().any(|c| "/\\:*?\"<>|".contains(c)));
        assert!(!clean.is_empty());
        assert_eq!(Scraper::safe_name(""), "Untitled");
        assert_eq!(Scraper::safe_name("normal file"), "normal file");
    }

    #[test]
    fn section_breadcrumbs_walk_to_root() {
        let root = section(1, "Root", None);
        let child = section(2, "Child", Some(1));
        let grand = section(3, "Grand", Some(2));
        let mut by_id = HashMap::new();
        by_id.insert(1, &root);
        by_id.insert(2, &child);
        by_id.insert(3, &grand);
        let parts = Scraper::section_breadcrumbs(&grand, &by_id);
        assert_eq!(parts, vec!["Root", "Child", "Grand"]);
    }

    #[test]
    fn section_breadcrumbs_no_parent() {
        let root = section(1, "Root", None);
        let mut by_id = HashMap::new();
        by_id.insert(1, &root);
        let parts = Scraper::section_breadcrumbs(&root, &by_id);
        assert_eq!(parts, vec!["Root"]);
    }

    #[test]
    fn file_matches_extension_and_type() {
        let pdf = File {
            id: 1,
            course_id: 1,
            section_id: None,
            name: "x".to_string(),
            url: "http://x".to_string(),
            r#type: "pdf".to_string(),
            size: None,
        };
        assert!(Scraper::file_matches(&pdf));

        let pdf_named = File {
            id: 2,
            course_id: 1,
            section_id: None,
            name: "x.pdf".to_string(),
            url: "http://x".to_string(),
            r#type: "application/pdf".to_string(),
            size: None,
        };
        assert!(Scraper::file_matches(&pdf_named));

        let exe = File {
            id: 3,
            course_id: 1,
            section_id: None,
            name: "x.exe".to_string(),
            url: "http://x".to_string(),
            r#type: "exe".to_string(),
            size: None,
        };
        assert!(!Scraper::file_matches(&exe));
    }

    #[test]
    fn file_display_name_restores_extension_from_type() {
        let f = File {
            id: 1,
            course_id: 1,
            section_id: None,
            name: "Proteins 1".to_string(),
            url: "http://x".to_string(),
            r#type: "pdf".to_string(),
            size: None,
        };
        assert_eq!(Scraper::file_display_name(&f), "Proteins 1.pdf");

        let f2 = File {
            id: 2,
            course_id: 1,
            section_id: None,
            name: "x.pdf".to_string(),
            url: "http://x".to_string(),
            r#type: "pdf".to_string(),
            size: None,
        };
        assert_eq!(Scraper::file_display_name(&f2), "x.pdf");
    }

    #[test]
    fn choose_level_value_errors_on_unknown_id() {
        let args = Args::parse_from(["mscsploit", "-t", "999"]);
        let scraper = Scraper::new(args).unwrap();
        let levels = vec![Level {
            id: 14,
            name: "Year 1".to_string(),
            description: None,
            icon_url: None,
            external_url: None,
            course_count: Some(5),
        }];
        let err = scraper.choose_level_value(&levels, Some(999)).unwrap_err();
        assert!(err.contains("No level with id 999"));
    }

    #[test]
    fn parse_and_format_sizes() {
        assert_eq!(Scraper::parse_size_bytes("587.0 KB"), Some(601088));
        assert_eq!(Scraper::parse_size_bytes("2 MB"), Some(2 * 1024 * 1024));
        assert_eq!(Scraper::parse_size_bytes("unknown"), None);
        assert_eq!(Scraper::format_bytes(512), "512 B");
        assert_eq!(Scraper::format_bytes(2048), "2 KB");
        assert_eq!(Scraper::format_bytes(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn section_root_id_walks_up() {
        let root = section(10, "Lectures", None);
        let child = section(11, "Lec 1", Some(10));
        let grand = section(12, "Slides", Some(11));
        let mut by_id = HashMap::new();
        by_id.insert(10, &root);
        by_id.insert(11, &child);
        by_id.insert(12, &grand);
        assert_eq!(Scraper::section_root_id(12, &by_id), 10);
        assert_eq!(Scraper::section_root_id(10, &by_id), 10);
    }
}
