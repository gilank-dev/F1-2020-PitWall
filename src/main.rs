#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use f1_2020_pitwall::desktop::{run_desktop_app, run_headless_server};

fn main() {
    let mut headless = false;
    let mut port_override: Option<u16> = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--headless" | "--server-only" => headless = true,
            "--port" => {
                if let Some(val) = args.next() {
                    port_override = val.parse::<u16>().ok();
                }
            }
            _ => {}
        }
    }

    let res = if headless {
        run_headless_server(port_override)
    } else {
        run_desktop_app(port_override)
    };

    if let Err(err) = res {
        eprintln!("F1-PitWall error: {err}");
        std::process::exit(1);
    }
}
