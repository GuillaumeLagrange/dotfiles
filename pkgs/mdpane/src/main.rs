//! mdpane URL: a bare web view (WebKitGTK), no browser around it, for the rendered markdown
//! nvim serves (nvim/lua/mdpane). guipane draws it in a zellij pane. The page's console goes to
//! stderr; `MDPANE_INSPECTOR=1` enables the web inspector.

use gtk4::prelude::*;
use webkit6::prelude::*;

fn main() -> gtk4::glib::ExitCode {
    let Some(url) = std::env::args().nth(1) else {
        eprintln!("usage: mdpane URL");
        return gtk4::glib::ExitCode::FAILURE;
    };
    let app = gtk4::Application::builder()
        .application_id("dev.mdpane")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        let view = webkit6::WebView::new();
        if let Some(settings) = WebViewExt::settings(&view) {
            settings.set_enable_write_console_messages_to_stdout(true);
            settings.set_enable_developer_extras(std::env::var_os("MDPANE_INSPECTOR").is_some());
        }
        view.load_uri(&url);
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("mdpane")
            .decorated(false)
            .child(&view)
            .build();
        window.present();
    });
    app.run_with_args(&[] as &[&str])
}
