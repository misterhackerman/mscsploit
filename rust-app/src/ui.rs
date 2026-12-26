//! GTK4 + libadwaita UI for MSCSPLOIT.
//!
//! Uses native Pango + HarfBuzz shaping for flawless Arabic RTL / mixed BiDi text,
//! Material 3–inspired tonal cards in both dark and light themes, animated
//! `AdwNavigationView` transitions, native `gtk4::FileDialog`, and live threaded
//! download progress.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::icons::{draw, Icon};
use adw::prelude::*;
use gtk::glib;
use gtk::pango;
use gtk4 as gtk;
use libadwaita as adw;

use crate::core::{Args, Course, CourseDetail, File as CourseFile, Level, Scraper, Section, UiMsg};

// ── Icon & color tone mapping from API `iconUrl` hints ───────────────────────

fn icon_meta(icon_url: Option<&str>, name_fallback: &str) -> (Icon, &'static str) {
    match icon_url.map(|s| s.to_lowercase()).as_deref() {
        Some("flask") => (Icon::Flask, "tone-emerald"),
        Some("microscope") => (Icon::Search, "tone-violet"),
        Some("dna" | "graduation") => (Icon::Book, "tone-indigo"),
        Some("heart-pulse") => (Icon::Pulse, "tone-rose"),
        Some("tooth" | "molar") => (Icon::Tooth, "tone-cyan"),
        Some("baby") => (Icon::Medical, "tone-amber"),
        Some("doctor" | "bone") => (Icon::Medical, "tone-cyan"),
        Some("book") => (Icon::Book, "tone-amber"),
        Some("sparkles") => (Icon::Book, "tone-violet"),
        Some("zap") => (Icon::Bolt, "tone-amber"),
        _ => {
            // Stable pleasant tone fallback based on name
            let tones = [
                "tone-cyan",
                "tone-emerald",
                "tone-indigo",
                "tone-amber",
                "tone-violet",
                "tone-rose",
            ];
            let hash: usize = name_fallback.bytes().map(|b| b as usize).sum();
            (Icon::File, tones[hash % tones.len()])
        }
    }
}

fn contains_arabic(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c as u32,
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
        )
    })
}

/// Starts with an Arabic letter (ignoring leading whitespace/punctuation).
fn starts_with_arabic(text: &str) -> bool {
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            return false;
        }
        if matches!(
            c as u32,
            0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
        ) {
            return true;
        }
    }
    false
}

/// Create a label with flawless Pango/HarfBuzz Arabic shaping and sensible BiDi direction.
fn make_text_label(text: &str, classes: &[&str], wrap: bool) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    for cls in classes {
        label.add_css_class(cls);
    }
    if starts_with_arabic(text) {
        label.set_direction(gtk::TextDirection::Rtl);
    }
    label.set_xalign(0.0);
    label.set_halign(if starts_with_arabic(text) {
        gtk::Align::Fill
    } else {
        gtk::Align::Start
    });
    label.set_hexpand(true);
    if wrap {
        label.set_wrap(true);
        label.set_wrap_mode(pango::WrapMode::WordChar);
    } else {
        label.set_ellipsize(pango::EllipsizeMode::End);
        label.set_single_line_mode(true);
    }
    label
}

fn make_icon_avatar(icon_url: Option<&str>, name: &str, large: bool) -> gtk::Box {
    let (icon, tone) = icon_meta(icon_url, name);
    let container = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    container.add_css_class("icon-avatar");
    container.add_css_class(tone);
    if large {
        container.add_css_class("large");
    }
    container.set_halign(gtk::Align::Center);
    container.set_valign(gtk::Align::Center);
    container.set_hexpand(false);
    container.set_vexpand(false);

    let img = draw(icon, if large { 26 } else { 20 });
    img.set_hexpand(true);
    img.set_vexpand(true);
    img.set_halign(gtk::Align::Center);
    img.set_valign(gtk::Align::Center);
    container.append(&img);
    container
}

fn make_pill(text: &str, extra_classes: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("pill-badge");
    for cls in extra_classes {
        label.add_css_class(cls);
    }
    label.set_halign(gtk::Align::Start);
    label.set_valign(gtk::Align::Center);
    label.set_hexpand(false);
    label
}

fn icon_button(icon: Icon, tooltip: &str) -> gtk::Button {
    let btn = gtk::Button::new();
    btn.set_has_frame(false);
    btn.set_size_request(36, 36);
    btn.set_halign(gtk::Align::Center);
    btn.set_valign(gtk::Align::Center);
    btn.set_child(Some(&draw(icon, 20)));
    btn.set_tooltip_text(Some(tooltip));
    btn.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    btn
}

fn make_stat_tile(value: &str, label_text: &str) -> (gtk::Box, gtk::Label) {
    let tile = gtk::Box::new(gtk::Orientation::Vertical, 2);
    tile.add_css_class("stat-tile");
    tile.set_hexpand(true);

    let val = gtk::Label::new(Some(value));
    val.add_css_class("stat-value");
    val.set_xalign(0.0);

    let lbl = gtk::Label::new(Some(label_text));
    lbl.add_css_class("stat-label");
    lbl.add_css_class("muted-text");
    lbl.set_xalign(0.0);

    tile.append(&val);
    tile.append(&lbl);
    (tile, val)
}

fn empty_args() -> Args {
    Args {
        category: None,
        course: None,
        folder: None,
        default_folder: true,
        verbose: false,
    }
}

fn default_download_folder() -> String {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    format!("{home}/dox/med")
}

fn open_external(target: &str) {
    let _ = std::process::Command::new("xdg-open").arg(target).spawn();
}

fn new_synced_theme_button(state: &Rc<AppState>) -> gtk::Button {
    let btn = icon_button(Icon::Theme, "Toggle light / dark theme");
    btn.add_css_class("flat");
    let st = Rc::clone(state);
    btn.connect_clicked(move |_| st.toggle_theme());
    btn
}

// ── Shared application state ─────────────────────────────────────────────────

// Keep successful responses briefly; refresh on the home page invalidates both caches.
type Cache<T> = RefCell<HashMap<i64, (Instant, T)>>;

fn cached<T: Clone>(cache: &Cache<T>, id: i64) -> Option<T> {
    let mut entries = cache.borrow_mut();
    entries.retain(|_, (when, _)| when.elapsed() < Duration::from_secs(180));
    entries.get(&id).map(|(_, data)| data.clone())
}

// Share HTTP connections across metadata requests. Download jobs retain independent counters.
async fn fetch<T: Send + 'static>(
    request: impl FnOnce(&Scraper) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    gtk::gio::spawn_blocking(move || {
        static API: std::sync::OnceLock<Scraper> = std::sync::OnceLock::new();
        if API.get().is_none() {
            let _ = API.set(Scraper::new(empty_args())?);
        }
        request(API.get().unwrap())
    })
    .await
    .map_err(|_| "Request worker stopped unexpectedly".to_owned())?
}

struct AppState {
    courses: Cache<Vec<Course>>,
    details: Cache<Rc<CourseDetail>>,
    generation: Cell<u64>,
    window: adw::ApplicationWindow,
    toast_overlay: adw::ToastOverlay,
    nav_view: adw::NavigationView,
    is_dark: Cell<bool>,
    base_folder: RefCell<String>,
    levels_content: RefCell<Option<gtk::Box>>,
}

impl AppState {
    fn show_toast(&self, message: &str) {
        let toast = adw::Toast::new(message);
        toast.set_timeout(3);
        self.toast_overlay.add_toast(toast);
    }

    fn apply_theme(&self) {
        let dark = self.is_dark.get();
        let manager = adw::StyleManager::default();
        if dark {
            manager.set_color_scheme(adw::ColorScheme::ForceDark);
            self.window.remove_css_class("theme-light");
            self.window.add_css_class("theme-dark");
        } else {
            manager.set_color_scheme(adw::ColorScheme::ForceLight);
            self.window.remove_css_class("theme-dark");
            self.window.add_css_class("theme-light");
        }
    }

    fn toggle_theme(&self) {
        self.is_dark.set(!self.is_dark.get());
        self.apply_theme();
    }
}

// ── Entry point ──────────────────────────────────────────────────────────────

pub fn build_ui(app: &adw::Application) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("MSCSPLOIT")
        .default_width(1080)
        .default_height(740)
        .width_request(760)
        .height_request(520)
        .build();
    window.add_css_class("msc-app");
    window.add_css_class("theme-dark");

    let toast_overlay = adw::ToastOverlay::new();
    let nav_view = adw::NavigationView::new();
    nav_view.set_animate_transitions(false);
    toast_overlay.set_child(Some(&nav_view));
    window.set_content(Some(&toast_overlay));

    let state = Rc::new(AppState {
        window: window.clone(),
        toast_overlay,
        nav_view: nav_view.clone(),
        is_dark: Cell::new(true),
        base_folder: RefCell::new(default_download_folder()),
        levels_content: RefCell::new(None),
        courses: Cache::default(),
        details: Cache::default(),
        generation: Cell::new(0),
    });
    state.apply_theme();

    let levels_page = build_levels_page(&state);
    nav_view.push(&levels_page);

    load_levels(&state);

    window.present();
}

// A static signal trace: GTK caches the drawing between repaints.
fn signal_trace() -> gtk::DrawingArea {
    let trace = gtk::DrawingArea::builder()
        .content_width(180)
        .content_height(100)
        .hexpand(true)
        .build();
    trace.set_draw_func(|_, cr, width, height| {
        use std::f64::consts::TAU;
        let w = width as f64;
        let h = height as f64;
        let dark = adw::StyleManager::default().is_dark();
        for x in (6..width).step_by(12) {
            for y in (6..height).step_by(12) {
                cr.rectangle(x as f64, y as f64, 1.5, 1.5);
            }
        }
        cr.set_source_rgba(0.31, 0.63, 0.93, 0.26);
        let _ = cr.fill();
        cr.set_line_width(0.85);
        for i in 0..21 {
            let t = i as f64 / 20.;
            cr.set_source_rgba(0.5 * t, 0.76 - t * 0.45, 0.95, 0.29);
            cr.move_to(0., h * (0.45 + 0.1 * t));
            cr.curve_to(
                w * 0.4,
                h * (1.6 - t * 1.8),
                w * 0.55,
                h * (1.2 * t - 0.55),
                w,
                h * (0.85 - t * 0.7),
            );
            let _ = cr.stroke();
        }
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        for (x, y) in [
            (0., 0.5),
            (0.24, 0.5),
            (0.29, 0.41),
            (0.34, 0.5),
            (0.42, 0.5),
            (0.46, 0.64),
            (0.52, 0.06),
            (0.58, 0.88),
            (0.63, 0.5),
            (0.71, 0.5),
            (0.76, 0.36),
            (0.82, 0.5),
            (0.96, 0.5),
        ] {
            cr.line_to(x * w, y * h);
        }
        for (size, alpha) in [(12., 0.06), (6., 0.16), (2., 1.)] {
            cr.set_line_width(size);
            if dark {
                cr.set_source_rgba(0.37, 1., 0.91, alpha);
            } else {
                cr.set_source_rgba(0., 0.43, 0.56, alpha);
            }
            let _ = cr.stroke_preserve();
        }
        cr.new_path();
        cr.arc(0.96 * w, h / 2., 3.5, 0., TAU);
        let _ = cr.fill();
    });
    trace
}

// ── Page 1: Levels (Home) ────────────────────────────────────────────────────

fn build_levels_page(state: &Rc<AppState>) -> adw::NavigationPage {
    let header = adw::HeaderBar::new();
    let title_widget = adw::WindowTitle::new("MSCSPLOIT", "");
    header.set_title_widget(Some(&title_widget));

    let refresh_btn = icon_button(Icon::Refresh, "Refresh levels");
    refresh_btn.add_css_class("flat");
    {
        let st = Rc::clone(state);
        refresh_btn.connect_clicked(move |_| {
            load_levels(&st);
        });
    }
    header.pack_end(&new_synced_theme_button(state));
    header.pack_end(&refresh_btn);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .build();

    let clamp = adw::Clamp::builder()
        .maximum_size(1040)
        .tightening_threshold(600)
        .build();

    let root_box = gtk::Box::new(gtk::Orientation::Vertical, 20);
    root_box.set_margin_top(22);
    root_box.set_margin_bottom(28);
    root_box.set_margin_start(24);
    root_box.set_margin_end(24);

    // Hero banner
    let hero = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    hero.add_css_class("hero-banner");
    hero.set_valign(gtk::Align::Start);

    let hero_text = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let eyebrow = gtk::Label::new(Some("MSC-MU   /   MUTAH UNIVERSITY"));
    eyebrow.add_css_class("eyebrow");
    eyebrow.set_xalign(0.);
    hero_text.append(&eyebrow);
    hero_text.set_valign(gtk::Align::Center);

    let hero_title = gtk::Label::new(Some("Course library"));
    hero_title.add_css_class("library-title");
    hero_title.add_css_class("hero-title");
    hero_title.set_xalign(0.0);

    let hero_sub = gtk::Label::new(Some("Choose a level to preview and download course files."));
    hero_sub.add_css_class("muted-text");
    hero_sub.set_xalign(0.0);
    hero_sub.set_wrap(true);

    hero_text.append(&hero_title);
    hero_text.append(&hero_sub);

    hero.append(&hero_text);
    hero.append(&signal_trace());
    root_box.append(&hero);

    // Dynamic body slot
    let content_slot = gtk::Box::new(gtk::Orientation::Vertical, 14);
    content_slot.set_vexpand(true);
    root_box.append(&content_slot);
    *state.levels_content.borrow_mut() = Some(content_slot);

    clamp.set_child(Some(&root_box));
    scrolled.set_child(Some(&clamp));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scrolled));

    adw::NavigationPage::builder()
        .title("Levels")
        .tag("levels")
        .child(&toolbar)
        .build()
}

fn clear_box(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn show_loading(container: &gtk::Box, message: &str) {
    clear_box(container);
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 12);
    box_.set_halign(gtk::Align::Center);
    box_.set_valign(gtk::Align::Center);
    box_.set_margin_top(64);
    box_.set_margin_bottom(64);

    let spinner = adw::Spinner::new();
    spinner.set_size_request(36, 36);
    spinner.set_halign(gtk::Align::Center);

    let lbl = gtk::Label::new(Some(message));
    lbl.add_css_class("muted-text");

    box_.append(&spinner);
    box_.append(&lbl);
    container.append(&box_);
}

fn show_error(container: &gtk::Box, title: &str, detail: &str, on_retry: impl Fn() + 'static) {
    clear_box(container);
    let status = adw::StatusPage::builder()
        .icon_name("dialog-error-symbolic")
        .title(title)
        .description(detail)
        .build();

    let retry = gtk::Button::with_label("Try Again");
    retry.add_css_class("cta-download");
    retry.set_halign(gtk::Align::Center);
    retry.connect_clicked(move |_| on_retry());
    status.set_child(Some(&retry));
    status.set_margin_top(24);
    container.append(&status);
}

fn load_levels(state: &Rc<AppState>) {
    let Some(container) = state.levels_content.borrow().clone() else {
        return;
    };
    show_loading(&container, "Fetching academic levels…");

    state.courses.borrow_mut().clear();
    state.details.borrow_mut().clear();
    let generation = state.generation.get() + 1;
    state.generation.set(generation);
    let st = Rc::clone(state);
    glib::spawn_future_local(async move {
        let result = fetch(Scraper::get_levels).await;
        if generation != st.generation.get() {
            return;
        }
        match result {
            Ok(levels) => render_levels(&st, &container, levels),
            Err(err) => show_error(&container, "Could not load levels", &err, move || {
                load_levels(&st)
            }),
        }
    });
}

fn render_levels(state: &Rc<AppState>, container: &gtk::Box, levels: Vec<Level>) {
    clear_box(container);

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let heading = gtk::Label::new(Some("ACADEMIC LEVELS"));
    heading.add_css_class("section-heading");
    heading.add_css_class("subtle-text");
    head.append(&heading);
    head.append(&make_pill(&format!("{}", levels.len()), &[]));
    container.append(&head);

    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .column_spacing(14)
        .row_spacing(14)
        .build();

    for level in levels {
        let is_external = level
            .external_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty());

        let btn = gtk::Button::new();
        btn.add_css_class("item-card");
        btn.set_hexpand(true);
        btn.set_has_frame(false);

        let card = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        card.set_valign(gtk::Align::Center);

        let avatar = make_icon_avatar(level.icon_url.as_deref(), &level.name, false);

        let text_col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        text_col.set_hexpand(true);
        text_col.set_valign(gtk::Align::Center);

        let title = make_text_label(&level.name, &["card-title"], true);
        text_col.append(&title);

        if let Some(desc) = level
            .description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty() && *d != level.name.trim())
        {
            let sub = make_text_label(desc, &["card-subtitle", "muted-text"], false);
            text_col.append(&sub);
        }

        let badge_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        badge_row.set_margin_top(4);
        if is_external {
            badge_row.append(&make_pill("External link", &["external"]));
        } else {
            let count = level.course_count.unwrap_or(0);
            let txt = if count == 1 {
                "1 course".to_string()
            } else {
                format!("{count} courses")
            };
            badge_row.append(&make_pill(&txt, &[]));
        }
        text_col.append(&badge_row);

        let chevron = draw(
            if is_external {
                Icon::External
            } else {
                Icon::Next
            },
            16,
        );
        chevron.add_css_class("subtle-text");
        chevron.set_valign(gtk::Align::Center);

        card.append(&avatar);
        card.append(&text_col);
        card.append(&chevron);

        btn.set_child(Some(&card));

        let st = Rc::clone(state);
        let lvl = level.clone();
        btn.connect_clicked(move |_| {
            if let Some(ext) = lvl
                .external_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            {
                open_external(ext);
                st.show_toast("Opened external link in your browser");
            } else {
                let page = build_courses_page(&st, lvl.clone());
                st.nav_view.push(&page);
            }
        });

        flow.insert(&btn, -1);
    }

    container.append(&flow);
}

// ── Page 2: Courses ──────────────────────────────────────────────────────────

fn build_courses_page(state: &Rc<AppState>, level: Level) -> adw::NavigationPage {
    let header = adw::HeaderBar::new();
    let title_widget = adw::WindowTitle::new(
        &level.name,
        &level
            .description
            .as_deref()
            .filter(|d| !d.trim().is_empty() && *d != level.name)
            .unwrap_or("Select a course"),
    );
    header.set_title_widget(Some(&title_widget));

    let search_toggle = gtk::ToggleButton::new();
    search_toggle.set_has_frame(false);
    search_toggle.set_child(Some(&draw(Icon::Search, 20)));
    search_toggle.update_property(&[gtk::accessible::Property::Label("Search courses")]);
    search_toggle.set_tooltip_text(Some("Search courses"));
    search_toggle.add_css_class("flat");

    header.pack_end(&new_synced_theme_button(state));
    header.pack_end(&search_toggle);

    // Search bar
    let search_entry = gtk::SearchEntry::builder()
        .search_delay(70)
        .placeholder_text("Search courses (English or Arabic)…")
        .hexpand(true)
        .build();
    search_entry.add_css_class("search-entry");

    let search_clamp = adw::Clamp::builder().maximum_size(640).build();
    search_clamp.set_child(Some(&search_entry));

    let search_bar = gtk::SearchBar::builder()
        .child(&search_clamp)
        .key_capture_widget(&state.window)
        .build();
    search_toggle
        .bind_property("active", &search_bar, "search-mode-enabled")
        .bidirectional()
        .sync_create()
        .build();

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .build();

    let clamp = adw::Clamp::builder()
        .maximum_size(1040)
        .tightening_threshold(600)
        .build();

    let content_slot = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content_slot.set_margin_top(20);
    content_slot.set_margin_bottom(28);
    content_slot.set_margin_start(24);
    content_slot.set_margin_end(24);

    clamp.set_child(Some(&content_slot));
    scrolled.set_child(Some(&clamp));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.add_top_bar(&search_bar);
    toolbar.set_content(Some(&scrolled));

    let courses_store: Rc<RefCell<Vec<Course>>> = Rc::new(RefCell::new(Vec::new()));

    // Wire live search filtering
    {
        let st = Rc::clone(state);
        let slot = content_slot.clone();
        let store = Rc::clone(&courses_store);
        let lvl = level.clone();
        search_entry.connect_search_changed(move |entry| {
            let list = store.borrow();
            if list.is_empty() {
                return;
            }
            let query = entry.text().to_string();
            render_courses(&st, &slot, &lvl, &list, &query);
        });
    }

    load_courses(
        state,
        &content_slot,
        level.clone(),
        courses_store,
        search_entry,
    );

    adw::NavigationPage::builder()
        .title(&level.name)
        .tag(&format!("level-{}", level.id))
        .child(&toolbar)
        .build()
}

fn load_courses(
    state: &Rc<AppState>,
    container: &gtk::Box,
    level: Level,
    store: Rc<RefCell<Vec<Course>>>,
    search_entry: gtk::SearchEntry,
) {
    let id = level.id;
    if let Some(courses) = cached(&state.courses, id) {
        render_courses(state, container, &level, &courses, &search_entry.text());
        *store.borrow_mut() = courses;
        return;
    }
    show_loading(container, "Fetching courses…");
    let st = Rc::clone(state);
    let slot = container.downgrade();
    let generation = st.generation.get();
    glib::spawn_future_local(async move {
        let result = fetch(move |s| s.get_courses(id)).await;
        let Some(cont) = slot.upgrade() else { return };
        if generation != st.generation.get() {
            return;
        }
        match result {
            Ok(courses) => {
                render_courses(&st, &cont, &level, &courses, &search_entry.text());
                st.courses
                    .borrow_mut()
                    .insert(id, (Instant::now(), courses.clone()));
                *store.borrow_mut() = courses;
            }
            Err(err) => show_error(&cont, "Could not load courses", &err, move || {
                if let Some(cont) = slot.upgrade() {
                    load_courses(
                        &st,
                        &cont,
                        level.clone(),
                        store.clone(),
                        search_entry.clone(),
                    );
                }
            }),
        }
    });
}

fn render_courses(
    state: &Rc<AppState>,
    container: &gtk::Box,
    level: &Level,
    courses: &[Course],
    query: &str,
) {
    clear_box(container);

    let q = query.trim().to_lowercase();
    let matches = |c: &&Course| {
        if q.is_empty() {
            return true;
        }
        c.name.to_lowercase().contains(&q)
            || c.description
                .as_deref()
                .is_some_and(|d| d.to_lowercase().contains(&q))
    };

    let available: Vec<&Course> = courses
        .iter()
        .filter(|c| !c.is_archived)
        .filter(matches)
        .collect();
    let archived: Vec<&Course> = courses
        .iter()
        .filter(|c| c.is_archived)
        .filter(matches)
        .collect();

    if available.is_empty() && archived.is_empty() {
        let status = adw::StatusPage::builder()
            .icon_name("edit-find-symbolic")
            .title(if q.is_empty() {
                "No courses in this level"
            } else {
                "No matching courses"
            })
            .description(if q.is_empty() {
                &level.name
            } else {
                "Try another search term."
            })
            .build();
        status.set_margin_top(40);
        container.append(&status);
        return;
    }

    let make_flow = |items: Vec<&Course>, is_archived_group: bool| -> gtk::FlowBox {
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(1)
            .max_children_per_line(3)
            .column_spacing(14)
            .row_spacing(14)
            .build();

        for course in items {
            let btn = gtk::Button::new();
            btn.add_css_class("item-card");
            if is_archived_group {
                btn.add_css_class("archived-card");
            }
            btn.set_hexpand(true);
            btn.set_has_frame(false);

            let card = gtk::Box::new(gtk::Orientation::Horizontal, 14);
            card.set_valign(gtk::Align::Center);

            let avatar = make_icon_avatar(course.icon_url.as_deref(), &course.name, false);

            let text_col = gtk::Box::new(gtk::Orientation::Vertical, 4);
            text_col.set_hexpand(true);
            text_col.set_valign(gtk::Align::Center);

            let title = make_text_label(&course.name, &["card-title"], true);
            text_col.append(&title);

            if let Some(desc) = course
                .description
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty() && *d != course.name.trim())
            {
                text_col.append(&make_text_label(
                    desc,
                    &["card-subtitle", "muted-text"],
                    false,
                ));
            }

            let badges = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            badges.set_margin_top(4);
            let fcount = course.file_count.unwrap_or(0);
            let ftext = if fcount == 1 {
                "1 file".to_string()
            } else {
                format!("{fcount} files")
            };
            badges.append(&make_pill(
                &ftext,
                if fcount == 0 { &["archived"] } else { &[] },
            ));
            if is_archived_group {
                badges.append(&make_pill("Archived", &["archived"]));
            }
            text_col.append(&badges);

            let chevron = draw(Icon::Next, 16);
            chevron.add_css_class("subtle-text");
            chevron.set_valign(gtk::Align::Center);

            card.append(&avatar);
            card.append(&text_col);
            card.append(&chevron);
            btn.set_child(Some(&card));

            let st = Rc::clone(state);
            let crs = (*course).clone();
            btn.connect_clicked(move |_| {
                let page = build_download_page(&st, crs.clone());
                st.nav_view.push(&page);
            });

            flow.insert(&btn, -1);
        }
        flow
    };

    if !available.is_empty() {
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let h = gtk::Label::new(Some("ACTIVE COURSES"));
        h.add_css_class("section-heading");
        h.add_css_class("subtle-text");
        head.append(&h);
        head.append(&make_pill(&format!("{}", available.len()), &[]));
        container.append(&head);
        container.append(&make_flow(available, false));
    }

    if !archived.is_empty() {
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.set_margin_top(10);
        let h = gtk::Label::new(Some("ARCHIVED COURSES"));
        h.add_css_class("section-heading");
        h.add_css_class("subtle-text");
        head.append(&h);
        head.append(&make_pill(&format!("{}", archived.len()), &["archived"]));
        container.append(&head);
        container.append(&make_flow(archived, true));
    }
}

// ── Page 3: Course Detail & Download ─────────────────────────────────────────

fn build_download_page(state: &Rc<AppState>, course: Course) -> adw::NavigationPage {
    let header = adw::HeaderBar::new();
    let title_widget = adw::WindowTitle::new(
        &course.name,
        course.description.as_deref().unwrap_or("Course files"),
    );
    header.set_title_widget(Some(&title_widget));

    let open_btn = icon_button(Icon::Folder, "Open course folder");
    open_btn.add_css_class("flat");
    {
        let st = Rc::clone(state);
        let cname = course.name.clone();
        open_btn.connect_clicked(move |_| {
            let path =
                PathBuf::from(st.base_folder.borrow().as_str()).join(Scraper::safe_name(&cname));
            if path.exists() {
                open_external(&path.display().to_string());
            } else {
                open_external(st.base_folder.borrow().as_str());
                st.show_toast("Course folder not created yet — opened destination folder");
            }
        });
    }

    header.pack_end(&new_synced_theme_button(state));
    header.pack_end(&open_btn);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .build();

    let clamp = adw::Clamp::builder()
        .maximum_size(940)
        .tightening_threshold(580)
        .build();

    let content_slot = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content_slot.set_margin_top(20);
    content_slot.set_margin_bottom(32);
    content_slot.set_margin_start(24);
    content_slot.set_margin_end(24);

    clamp.set_child(Some(&content_slot));
    scrolled.set_child(Some(&clamp));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scrolled));

    load_course_detail(state, &content_slot, course.clone());

    adw::NavigationPage::builder()
        .title(&course.name)
        .tag(&format!("course-{}", course.id))
        .child(&toolbar)
        .build()
}

fn load_course_detail(state: &Rc<AppState>, container: &gtk::Box, course: Course) {
    let id = course.id;
    if let Some(detail) = cached(&state.details, id) {
        render_course_detail(state, container, &course, detail);
        return;
    }
    show_loading(container, "Loading sections and files…");
    let st = Rc::clone(state);
    let slot = container.downgrade();
    let generation = st.generation.get();
    glib::spawn_future_local(async move {
        let result = fetch(move |s| s.get_course_detail(id)).await;
        let Some(cont) = slot.upgrade() else { return };
        if generation != st.generation.get() {
            return;
        }
        match result {
            Ok(detail) => {
                let detail = Rc::new(detail);
                st.details
                    .borrow_mut()
                    .insert(id, (Instant::now(), detail.clone()));
                render_course_detail(&st, &cont, &course, detail);
            }
            Err(err) => show_error(&cont, "Could not load course details", &err, move || {
                if let Some(cont) = slot.upgrade() {
                    load_course_detail(&st, &cont, course.clone());
                }
            }),
        }
    });
}

fn total_size_for_files(files: &[&CourseFile]) -> u64 {
    files
        .iter()
        .filter_map(|f| f.size.as_deref().and_then(Scraper::parse_size_bytes))
        .sum()
}

/// Group files by their top-level (root) section id (`None` = unsorted files).
struct RootGroup {
    key: Option<i64>,
    name: String,
    sort_order: i64,
    files: Vec<(CourseFile, String)>, // (file, breadcrumb relative to root)
}

fn build_root_groups(detail: &CourseDetail) -> Vec<RootGroup> {
    let by_id: HashMap<i64, &Section> = detail.sections.iter().map(|s| (s.id, s)).collect();
    let mut groups: HashMap<Option<i64>, RootGroup> = HashMap::new();

    for sec in &detail.sections {
        let is_root = sec.parent_id.is_none_or(|pid| !by_id.contains_key(&pid));
        if is_root {
            groups.entry(Some(sec.id)).or_insert_with(|| RootGroup {
                key: Some(sec.id),
                name: sec.name.clone(),
                sort_order: sec.sort_order,
                files: Vec::new(),
            });
        }
    }

    for file in &detail.files {
        let (root_key, rel_label) = match file.section_id {
            Some(sid) if by_id.contains_key(&sid) => {
                let root_id = Scraper::section_root_id(sid, &by_id);
                let sec = by_id[&sid];
                let crumbs = Scraper::section_breadcrumbs(sec, &by_id);
                let sub = if crumbs.len() > 1 {
                    crumbs[1..].join(" › ")
                } else {
                    String::new()
                };
                (Some(root_id), sub)
            }
            _ => (None, String::new()),
        };

        let group = groups.entry(root_key).or_insert_with(|| {
            let name = match root_key {
                Some(id) => by_id
                    .get(&id)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "Section".to_string()),
                None => "General Files".to_string(),
            };
            RootGroup {
                key: root_key,
                name,
                sort_order: i64::MAX,
                files: Vec::new(),
            }
        });
        group.files.push((file.clone(), rel_label));
    }

    let mut list: Vec<RootGroup> = groups
        .into_values()
        .filter(|g| !g.files.is_empty())
        .collect();

    list.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

fn populate_files(files_list: &gtk::Box, group: &RootGroup) {
    for (file, sub_crumb) in &group.files {
        let frow = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        frow.add_css_class("file-row");
        frow.set_valign(gtk::Align::Center);

        let ficon = draw(Icon::File, 16);
        ficon.add_css_class("subtle-text");

        let text_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        text_col.set_hexpand(true);
        let display = Scraper::file_display_name(file);
        text_col.append(&make_text_label(&display, &["file-name"], false));
        if !sub_crumb.is_empty() {
            text_col.append(&make_text_label(
                sub_crumb,
                &["card-subtitle", "subtle-text"],
                false,
            ));
        }

        let ext_text = file.r#type.trim().to_uppercase();
        let ext_pill = make_pill(
            if ext_text.is_empty() {
                "FILE"
            } else {
                &ext_text
            },
            &["tiny"],
        );

        frow.append(&ficon);
        frow.append(&text_col);
        if let Some(sz) = file.size.as_deref().filter(|s| !s.trim().is_empty()) {
            let sz_lbl = gtk::Label::new(Some(sz));
            sz_lbl.add_css_class("card-subtitle");
            sz_lbl.add_css_class("subtle-text");
            frow.append(&sz_lbl);
        }
        frow.append(&ext_pill);
        files_list.append(&frow);
    }
}

fn render_course_detail(
    state: &Rc<AppState>,
    container: &gtk::Box,
    course: &Course,
    detail: Rc<CourseDetail>,
) {
    clear_box(container);

    let root_groups = Rc::new(build_root_groups(&detail));
    let selected_groups: Rc<RefCell<HashSet<Option<i64>>>> =
        Rc::new(RefCell::new(root_groups.iter().map(|g| g.key).collect()));
    let detail_rc = detail;

    let all_matching: Vec<&CourseFile> = detail_rc
        .files
        .iter()
        .filter(|f| Scraper::file_matches(f))
        .collect();
    let total_bytes = total_size_for_files(&all_matching);

    // ── Hero summary card ────────────────────────────────────────────────────
    let hero = gtk::Box::new(gtk::Orientation::Vertical, 16);
    hero.add_css_class("hero-banner");

    let hero_top = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    hero_top.set_valign(gtk::Align::Center);
    let big_avatar = make_icon_avatar(course.icon_url.as_deref(), &course.name, true);

    let hero_titles = gtk::Box::new(gtk::Orientation::Vertical, 4);
    hero_titles.set_hexpand(true);
    hero_titles.set_valign(gtk::Align::Center);

    let title_lbl = make_text_label(&course.name, &["hero-title"], true);
    hero_titles.append(&title_lbl);

    let sub_text = course
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .unwrap_or("Ready to download lectures, labs, and summaries");
    hero_titles.append(&make_text_label(sub_text, &["muted-text"], true));

    if course.is_archived {
        let badge = make_pill("Archived", &["archived"]);
        badge.set_margin_top(4);
        hero_titles.append(&badge);
    }

    hero_top.append(&big_avatar);
    hero_top.append(&hero_titles);
    hero.append(&hero_top);

    let stats_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    stats_row.set_homogeneous(true);
    let (tile_files, _) = make_stat_tile(&all_matching.len().to_string(), "Downloadable Files");
    let (tile_secs, _) = make_stat_tile(&root_groups.len().to_string(), "Top Sections");
    let size_display = if total_bytes > 0 {
        Scraper::format_bytes(total_bytes)
    } else {
        "—".to_string()
    };
    let (tile_size, _) = make_stat_tile(&size_display, "Approx. Size");
    stats_row.append(&tile_files);
    stats_row.append(&tile_secs);
    stats_row.append(&tile_size);
    hero.append(&stats_row);

    container.append(&hero);

    // ── Destination & Download CTA card ──────────────────────────────────────
    let dl_card = gtk::Box::new(gtk::Orientation::Vertical, 14);
    dl_card.add_css_class("surface-card");

    let dest_title = gtk::Label::new(Some("DESTINATION FOLDER"));
    dest_title.add_css_class("section-heading");
    dest_title.add_css_class("subtle-text");
    dest_title.set_xalign(0.0);
    dl_card.append(&dest_title);

    let folder_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let course_safe = Scraper::safe_name(&course.name);
    let path_label = gtk::Label::new(Some(&format!(
        "{}/{}",
        state.base_folder.borrow().trim_end_matches('/'),
        course_safe
    )));
    path_label.add_css_class("folder-path-box");
    path_label.set_xalign(0.0);
    path_label.set_hexpand(true);
    path_label.set_ellipsize(pango::EllipsizeMode::Middle);
    if contains_arabic(&course_safe) {
        path_label.set_direction(gtk::TextDirection::Ltr);
    }

    let browse_btn = gtk::Button::with_label("Change…");
    browse_btn.add_css_class("secondary-pill");
    {
        let st = Rc::clone(state);
        let pl = path_label.clone();
        let cs = course_safe.clone();
        browse_btn.connect_clicked(move |_| {
            let dialog = gtk::FileDialog::builder()
                .title("Choose Download Folder")
                .build();
            let initial = PathBuf::from(st.base_folder.borrow().as_str());
            if initial.is_dir() {
                dialog.set_initial_folder(Some(&gtk::gio::File::for_path(initial)));
            }
            let st_cb = Rc::clone(&st);
            let pl_cb = pl.clone();
            let cs_cb = cs.clone();
            dialog.select_folder(
                Some(&st.window),
                None::<&gtk::gio::Cancellable>,
                move |res| {
                    if let Ok(file) = res {
                        if let Some(p) = file.path() {
                            let s = p.display().to_string();
                            *st_cb.base_folder.borrow_mut() = s.clone();
                            pl_cb.set_text(&format!("{}/{cs_cb}", s.trim_end_matches('/')));
                        }
                    }
                },
            );
        });
    }

    folder_row.append(&path_label);
    folder_row.append(&browse_btn);
    dl_card.append(&folder_row);

    // CTA action bar
    let cta_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    cta_row.set_margin_top(4);
    cta_row.set_valign(gtk::Align::Center);

    let cta_btn = gtk::Button::with_label(&format!("Download {} files", all_matching.len()));
    cta_btn.add_css_class("cta-download");
    cta_btn.set_sensitive(!all_matching.is_empty());

    let dl_spinner = adw::Spinner::new();
    dl_spinner.set_visible(false);
    dl_spinner.set_size_request(20, 20);

    let selection_hint = gtk::Label::new(Some(&format!(
        "{} of {} sections selected",
        root_groups.len(),
        root_groups.len()
    )));
    selection_hint.add_css_class("muted-text");
    selection_hint.set_hexpand(true);
    selection_hint.set_xalign(1.0);

    cta_row.append(&cta_btn);
    cta_row.append(&dl_spinner);
    cta_row.append(&selection_hint);
    dl_card.append(&cta_row);

    container.append(&dl_card);

    // ── Live Progress Card (revealed when downloading) ───────────────────────
    let prog_card = gtk::Box::new(gtk::Orientation::Vertical, 12);
    prog_card.add_css_class("surface-card");
    prog_card.set_visible(false);

    let prog_top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let prog_status = gtk::Label::new(Some("Preparing download…"));
    prog_status.add_css_class("card-title");
    prog_status.set_xalign(0.0);
    prog_status.set_hexpand(true);

    let prog_fraction = gtk::Label::new(Some("0 / 0"));
    prog_fraction.add_css_class("muted-text");

    prog_top.append(&prog_status);
    prog_top.append(&prog_fraction);
    prog_card.append(&prog_top);

    let progress_bar = gtk::ProgressBar::new();
    progress_bar.add_css_class("msc-progress");
    prog_card.append(&progress_bar);

    let counters_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let dl_pill = make_pill("0 downloaded", &["success"]);
    let sk_pill = make_pill("0 skipped", &["warning"]);
    let fl_pill = make_pill("0 failed", &["danger"]);
    let current_lbl = gtk::Label::new(Some(""));
    current_lbl.add_css_class("card-subtitle");
    current_lbl.add_css_class("subtle-text");
    current_lbl.set_hexpand(true);
    current_lbl.set_xalign(1.0);
    current_lbl.set_ellipsize(pango::EllipsizeMode::Middle);

    counters_row.append(&dl_pill);
    counters_row.append(&sk_pill);
    counters_row.append(&fl_pill);
    counters_row.append(&current_lbl);
    prog_card.append(&counters_row);

    let log_buffer = gtk::TextBuffer::new(None);
    let log_view = gtk::TextView::builder()
        .buffer(&log_buffer)
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
    log_view.add_css_class("log-view");

    let log_scroll = gtk::ScrolledWindow::builder()
        .child(&log_view)
        .min_content_height(140)
        .max_content_height(220)
        .propagate_natural_height(true)
        .build();

    let log_expander = gtk::Expander::builder()
        .label("Activity log")
        .child(&log_scroll)
        .build();
    prog_card.append(&log_expander);

    container.append(&prog_card);

    // ── Section selector & file preview ──────────────────────────────────────
    if !root_groups.is_empty() {
        let sec_head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        sec_head.set_margin_top(6);

        let sec_title = gtk::Label::new(Some("SECTIONS & FILES"));
        sec_title.add_css_class("section-heading");
        sec_title.add_css_class("subtle-text");
        sec_title.set_hexpand(true);
        sec_title.set_xalign(0.0);

        let select_all_btn = gtk::Button::with_label("Select All");
        select_all_btn.add_css_class("flat");
        select_all_btn.add_css_class("card-subtitle");

        let select_none_btn = gtk::Button::with_label("Clear");
        select_none_btn.add_css_class("flat");
        select_none_btn.add_css_class("card-subtitle");

        sec_head.append(&sec_title);
        sec_head.append(&select_all_btn);
        sec_head.append(&select_none_btn);
        container.append(&sec_head);

        let checkboxes: Rc<RefCell<Vec<(Option<i64>, gtk::CheckButton)>>> =
            Rc::new(RefCell::new(Vec::new()));

        let update_cta = {
            let rg = Rc::clone(&root_groups);
            let sel = Rc::clone(&selected_groups);
            let cta = cta_btn.clone();
            let hint = selection_hint.clone();
            Rc::new(move || {
                let s = sel.borrow();
                let count: usize = rg
                    .iter()
                    .filter(|g| s.contains(&g.key))
                    .map(|g| g.files.len())
                    .sum();
                let label = if count == 1 {
                    "Download 1 file".to_string()
                } else {
                    format!("Download {count} files")
                };
                cta.set_label(&label);
                cta.set_sensitive(count > 0);
                hint.set_text(&format!("{} of {} sections selected", s.len(), rg.len()));
            })
        };

        for (index, group) in root_groups.iter().enumerate() {
            let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
            card.add_css_class("section-card");

            let top_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            top_row.set_margin_top(10);
            top_row.set_margin_bottom(10);
            top_row.set_margin_start(14);
            top_row.set_margin_end(14);
            top_row.set_valign(gtk::Align::Center);

            let check = gtk::CheckButton::new();
            check.set_active(true);
            checkboxes.borrow_mut().push((group.key, check.clone()));

            let sec_name = make_text_label(&group.name, &["card-title"], true);

            let group_file_refs: Vec<&CourseFile> = group.files.iter().map(|(f, _)| f).collect();
            let g_bytes = total_size_for_files(&group_file_refs);
            let g_count = make_pill(
                &format!(
                    "{} {}",
                    group.files.len(),
                    if group.files.len() == 1 {
                        "file"
                    } else {
                        "files"
                    }
                ),
                &[],
            );

            let toggle_btn = gtk::ToggleButton::new();
            toggle_btn.set_icon_name("pan-end-symbolic");
            toggle_btn.add_css_class("flat");
            toggle_btn.set_tooltip_text(Some("Show files in this section"));

            top_row.append(&check);
            top_row.append(&sec_name);
            if g_bytes > 0 {
                let sz = gtk::Label::new(Some(&Scraper::format_bytes(g_bytes)));
                sz.add_css_class("card-subtitle");
                sz.add_css_class("subtle-text");
                top_row.append(&sz);
            }
            top_row.append(&g_count);
            top_row.append(&toggle_btn);
            card.append(&top_row);

            // Collapsible file list inside the section
            let files_list = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let revealer = gtk::Revealer::builder()
                .transition_type(gtk::RevealerTransitionType::SlideDown)
                .transition_duration(95)
                .reveal_child(false)
                .child(&files_list)
                .build();

            {
                let groups = root_groups.clone();
                let rev = revealer.clone();
                toggle_btn.connect_toggled(move |tb| {
                    let active = tb.is_active();
                    if active && files_list.first_child().is_none() {
                        populate_files(&files_list, &groups[index]);
                    }
                    rev.set_reveal_child(active);
                    tb.set_icon_name(if active {
                        "pan-down-symbolic"
                    } else {
                        "pan-end-symbolic"
                    });
                });
            }

            {
                let key = group.key;
                let sel = Rc::clone(&selected_groups);
                let upd = Rc::clone(&update_cta);
                check.connect_toggled(move |cb| {
                    if cb.is_active() {
                        sel.borrow_mut().insert(key);
                    } else {
                        sel.borrow_mut().remove(&key);
                    }
                    upd();
                });
            }

            card.append(&revealer);
            container.append(&card);
        }

        // Select All / Clear wiring
        {
            let cbs = Rc::clone(&checkboxes);
            select_all_btn.connect_clicked(move |_| {
                for (_, cb) in cbs.borrow().iter() {
                    cb.set_active(true);
                }
            });
        }
        {
            let cbs = Rc::clone(&checkboxes);
            select_none_btn.connect_clicked(move |_| {
                for (_, cb) in cbs.borrow().iter() {
                    cb.set_active(false);
                }
            });
        }
    }

    // ── Download button click handler ────────────────────────────────────────
    {
        let st = Rc::clone(state);
        let detail_dl = Rc::clone(&detail_rc);
        let sel = Rc::clone(&selected_groups);
        let rg = Rc::clone(&root_groups);
        let browse = browse_btn.clone();
        let spinner = dl_spinner.clone();
        let p_card = prog_card.clone();
        let p_status = prog_status.clone();
        let p_frac = prog_fraction.clone();
        let p_bar = progress_bar.clone();
        let p_dl = dl_pill.clone();
        let p_sk = sk_pill.clone();
        let p_fl = fl_pill.clone();
        let p_cur = current_lbl.clone();
        let buf = log_buffer.clone();
        let lv = log_view.clone();
        let course_safe_dl = course_safe.clone();

        cta_btn.connect_clicked(move |cta| {
            let selected = sel.borrow().clone();
            let chosen_files: Vec<CourseFile> = rg
                .iter()
                .filter(|g| selected.contains(&g.key))
                .flat_map(|g| g.files.iter().map(|(f, _)| f.clone()))
                .collect();

            if chosen_files.is_empty() {
                st.show_toast("Select at least one section to download");
                return;
            }

            let target_dir =
                PathBuf::from(st.base_folder.borrow().as_str()).join(&course_safe_dl);
            let sections = detail_dl.sections.clone();
            let total_planned = chosen_files.len();

            // UI → downloading state
            cta.set_sensitive(false);
            cta.set_label("Downloading…");
            browse.set_sensitive(false);
            spinner.set_visible(true);
            p_card.set_visible(true);
            p_status.set_text("Downloading files…");
            p_frac.set_text(&format!("0 / {total_planned}"));
            p_bar.set_fraction(0.0);
            p_dl.set_text("0 downloaded");
            p_sk.set_text("0 skipped");
            p_fl.set_text("0 failed");
            p_cur.set_text("Preparing…");
            buf.set_text("");

            let (tx, rx) = mpsc::channel::<UiMsg>();
            thread::spawn(move || {
                let started = std::time::Instant::now();
                let scraper = match Scraper::new(empty_args()) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tx.send(UiMsg::Error(e));
                        return;
                    }
                };
                if let Err(e) = std::fs::create_dir_all(&target_dir) {
                    let _ = tx.send(UiMsg::Error(format!(
                        "Cannot create folder {}: {e}",
                        target_dir.display()
                    )));
                    return;
                }
                match scraper.download_files(&chosen_files, &sections, &target_dir, &tx) {
                    Ok((downloaded, skipped, failed)) => {
                        let _ = tx.send(UiMsg::Done {
                            downloaded,
                            skipped,
                            failed,
                            elapsed: started.elapsed(),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(UiMsg::Error(e));
                    }
                }
            });

            // Poll channel on main thread
            let st_poll = Rc::clone(&st);
            let cta_p = cta.clone();
            let browse_p = browse.clone();
            let spinner_p = spinner.clone();
            let p_status_p = p_status.clone();
            let p_frac_p = p_frac.clone();
            let p_bar_p = p_bar.clone();
            let p_dl_p = p_dl.clone();
            let p_sk_p = p_sk.clone();
            let p_fl_p = p_fl.clone();
            let p_cur_p = p_cur.clone();
            let buf_p = buf.clone();
            let lv_p = lv.clone();

            let append_log = move |line: &str| {
                let mut end = buf_p.end_iter();
                buf_p.insert(&mut end, &format!("{line}\n"));
                let end_after = buf_p.end_iter();
                let mark = buf_p.create_mark(None, &end_after, false);
                lv_p.scroll_to_mark(&mark, 0.0, false, 0.0, 1.0);
                buf_p.delete_mark(&mark);
            };

            glib::timeout_add_local(Duration::from_millis(50), move || {
                // Existing files can finish in bursts. Paint once per batch, retaining every log line.
                let mut lines = Vec::new();
                let mut latest = None;
                let terminal = loop {
                    match rx.try_recv() {
                        Ok(UiMsg::Log(line)) => lines.push(line),
                        Ok(progress @ UiMsg::Progress { .. }) => latest = Some(progress),
                        other => break other,
                    }
                };
                if !lines.is_empty() {
                    append_log(&lines.join("\n"));
                }
                for message in latest.into_iter().map(Ok).chain([terminal]) {
                match message {
                    Ok(UiMsg::Progress {
                        done,
                        total,
                        downloaded,
                        skipped,
                        failed,
                        current,
                    }) => {
                        let frac = if total > 0 {
                            (done as f64 / total as f64).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        p_bar_p.set_fraction(frac);
                        p_frac_p.set_text(&format!("{done} / {total}"));
                        p_dl_p.set_text(&format!("{downloaded} downloaded"));
                        p_sk_p.set_text(&format!("{skipped} skipped"));
                        p_fl_p.set_text(&format!("{failed} failed"));
                        p_cur_p.set_text(&current);
                    }
                    Ok(UiMsg::Log(line)) => {
                        append_log(&line);
                    }
                    Ok(UiMsg::Status(line)) => {
                        p_cur_p.set_text(&line);
                    }
                    Ok(UiMsg::Done {
                        downloaded,
                        skipped,
                        failed,
                        elapsed,
                    }) => {
                        p_bar_p.set_fraction(1.0);
                        spinner_p.set_visible(false);
                        cta_p.set_sensitive(true);
                        cta_p.set_label(&format!("Download {total_planned} files"));
                        browse_p.set_sensitive(true);
                        p_dl_p.set_text(&format!("{downloaded} downloaded"));
                        p_sk_p.set_text(&format!("{skipped} skipped"));
                        p_fl_p.set_text(&format!("{failed} failed"));
                        let summary = format!(
                            "Finished in {:.1}s — {downloaded} downloaded, {skipped} skipped, {failed} failed",
                            elapsed.as_secs_f32()
                        );
                        p_status_p.set_text(if failed == 0 {
                            "Download complete"
                        } else {
                            "Finished with errors"
                        });
                        p_cur_p.set_text(&format!("{:.1}s", elapsed.as_secs_f32()));
                        append_log(&summary);
                        st_poll.show_toast(&summary);
                        return glib::ControlFlow::Break;
                    }
                    Ok(UiMsg::Error(err)) => {
                        spinner_p.set_visible(false);
                        cta_p.set_sensitive(true);
                        cta_p.set_label(&format!("Download {total_planned} files"));
                        browse_p.set_sensitive(true);
                        p_status_p.set_text("Download failed");
                        p_cur_p.set_text(&err);
                        append_log(&format!("Error: {err}"));
                        st_poll.show_toast(&format!("Download error: {err}"));
                        return glib::ControlFlow::Break;
                    }
                    Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        spinner_p.set_visible(false);
                        cta_p.set_sensitive(true);
                        browse_p.set_sensitive(true);
                        return glib::ControlFlow::Break;
                    }
                }
                }
                glib::ControlFlow::Continue
            });
        });
    }
}
