//! dlss5-autopilot: the tool. dlss5_app::main parses the command line; with
//! no command it opens the egui window (winapp::start_window).
//!
//! The window's Core/Backend come from `backends()`: dlss5-backend on this
//! machine, with the window's art, pictures and clipboard (visual.rs).

#![windows_subsystem = "windows"]
#![allow(clippy::result_large_err)]

use std::sync::Arc;

use dlss5_ui::rt::Backends;

struct Console {
    attached: bool,
}

impl dlss5_app::Out for Console {
    fn console(&mut self) {
        if !self.attached {
            // the exe has no console of its own: write to the terminal that started it
            unsafe { windows_sys::Win32::System::Console::AttachConsole(u32::MAX) };
            self.attached = true;
        }
    }
    fn out(&mut self, s: &str) {
        use std::io::Write;
        let _ = std::io::stdout().write_all(s.as_bytes());
        let _ = std::io::stdout().flush();
    }
    fn err(&mut self, s: &str) {
        use std::io::Write;
        let _ = std::io::stderr().write_all(s.as_bytes());
    }
}

fn backends() -> Backends {
    // covers::lookup itself reads the "online pictures" setting
    dlss5_ui::art::set_fetcher(Some(Arc::new(dlss5_net::fetch::Http::default())));
    let b = Arc::new(dlss5_backend::Backend { visual: Some(Arc::new(dlss5_ui::visual::Visual)), ..dlss5_backend::Backend::live() });
    (b.clone(), b)
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut out = Console { attached: false };
    let log_path = dlss5_core::log::path().to_string_lossy().into_owned();
    let mut start = || -> dlss5_core::py::err::PyResult<i32> { Ok(dlss5_ui::winapp::start_window(backends(), &log_path)) };
    let code = match dlss5_app::main(&argv, &dlss5_app::Real, &mut out, &mut start) {
        Ok(c) => c,
        Err(e) => {
            dlss5_core::log::exception("the command line", &e);
            1
        }
    };
    std::process::exit(code);
}
