//! MSCSPLOIT — native GTK4 + libadwaita desktop app.
//! Interactive course downloader for msc-mu.com with full Arabic RTL shaping
//! (Pango + HarfBuzz), dark/light Material-inspired themes, section selection,
//! and live threaded download progress.

mod core;
mod icons;
mod ui;

use adw::prelude::*;
use gtk::gdk::Display;
use gtk4 as gtk;
use libadwaita as adw;

const APP_ID: &str = "com.mscmu.mscsploit";
const STYLESHEET: &str = include_str!("style.css");

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLESHEET);
    if let Some(display) = Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn main() -> gtk::glib::ExitCode {
    // Respect a deliberate per-user AT-SPI mask before GTK starts any threads.
    // Never override an explicit GTK choice or an existing accessibility bus.
    #[cfg(target_os = "linux")]
    if std::env::var_os("GTK_A11Y").is_none() && std::env::var_os("AT_SPI_BUS_ADDRESS").is_none() {
        let unit = gtk::glib::user_config_dir().join("systemd/user/at-spi-dbus-bus.service");
        if std::fs::read_link(unit).is_ok_and(|p| p == std::path::Path::new("/dev/null")) {
            std::env::set_var("GTK_A11Y", "none");
        }
    }
    let app = adw::Application::builder().application_id(APP_ID).build();

    app.connect_startup(|_| {
        load_css();
    });

    app.connect_activate(|app| {
        ui::build_ui(app);
    });

    app.run()
}
