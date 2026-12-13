//! Native Windows Desktop Window (tao + WebView2 wry) + System Tray (Low-RAM Mode).

use std::sync::Arc;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Fullscreen, Icon as WinIcon, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon as TrayIconImg, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use wry::WebViewBuilder;

use crate::runtime::PitWallRuntime;
use crate::web::server::start_http_server;

#[derive(Debug, Clone)]
enum UserEvent {
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    HideToTray,
    SetFullscreen(Option<bool>),
}

fn generate_f1_icon_rgba() -> Vec<u8> {
    let w = 32usize;
    let h = 32usize;
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            // Rounded dark carbon square
            let edge = (x < 2 || x >= 30 || y < 2 || y >= 30)
                && ((x < 3 && y < 3) || (x >= 29 && y < 3) || (x < 3 && y >= 29) || (x >= 29 && y >= 29));
            if edge {
                continue;
            }
            let mut r = 11u8;
            let mut g = 15u8;
            let mut b = 23u8;

            // FIA Crimson top bar + diagonal F1 chevron
            if y >= 5 && y <= 8 && x >= 5 && x <= 26 {
                r = 225;
                g = 6;
                b = 0;
            } else if y >= 11 && y <= 25 {
                // Stylized "F" + "1" speed block
                let in_f = (x >= 6 && x <= 9)
                    || (y >= 11 && y <= 14 && x >= 6 && x <= 19)
                    || (y >= 17 && y <= 19 && x >= 6 && x <= 16);
                let in_1 = (x >= 21 && x <= 25 && y >= 11 && y <= 25)
                    || (y >= 11 && y <= 14 && x >= 19 && x <= 25);
                if in_f {
                    r = 241;
                    g = 245;
                    b = 251;
                } else if in_1 {
                    r = 225;
                    g = 6;
                    b = 0;
                }
            }
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }
    rgba
}

fn open_default_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
}

pub fn run_headless_server(port_override: Option<u16>) -> anyhow::Result<()> {
    let tokio_rt = tokio::runtime::Runtime::new()?;
    let handle = tokio_rt.handle().clone();
    let rt = PitWallRuntime::start(handle.clone());
    let (host, cfg_port) = rt
        .config
        .read()
        .map(|c| (c.web_host.clone(), c.web_port))
        .unwrap_or_else(|_| ("0.0.0.0".into(), 8765));
    let port = port_override.unwrap_or(cfg_port);

    let bound = tokio_rt.block_on(async {
        match start_http_server(Arc::clone(&rt), host.clone(), port, false).await {
            Ok(a) => Ok(a),
            Err(_) => start_http_server(Arc::clone(&rt), host, 0, false).await,
        }
    })?;

    println!("PITWALL_READY http://127.0.0.1:{}/", bound.port());
    tokio_rt.block_on(std::future::pending::<()>());
    Ok(())
}

pub fn run_desktop_app(port_override: Option<u16>) -> anyhow::Result<()> {
    let tokio_rt = tokio::runtime::Runtime::new()?;
    let handle = tokio_rt.handle().clone();
    let rt = PitWallRuntime::start(handle.clone());

    let (host, cfg_port) = rt
        .config
        .read()
        .map(|c| (c.web_host.clone(), c.web_port))
        .unwrap_or_else(|_| ("0.0.0.0".into(), 8765));
    let port = port_override.unwrap_or(cfg_port);

    let bound = tokio_rt.block_on(async {
        match start_http_server(Arc::clone(&rt), host.clone(), port, true).await {
            Ok(a) => Ok(a),
            Err(_) => start_http_server(Arc::clone(&rt), host, 0, true).await,
        }
    })?;

    let local_url = format!("http://127.0.0.1:{}/", bound.port());
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let hide_proxy = proxy.clone();
    rt.set_hide_tray_callback(Arc::new(move || {
        let _ = hide_proxy.send_event(UserEvent::HideToTray);
    }));

    let fs_proxy = proxy.clone();
    rt.set_fullscreen_callback(Arc::new(move |target| {
        let _ = fs_proxy.send_event(UserEvent::SetFullscreen(target));
    }));

    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |ev| {
        let _ = tray_proxy.send_event(UserEvent::Tray(ev));
    }));

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |ev| {
        let _ = menu_proxy.send_event(UserEvent::Menu(ev));
    })));

    let rgba = generate_f1_icon_rgba();
    let win_icon = WinIcon::from_rgba(rgba.clone(), 32, 32).ok();
    let tray_icon_img = TrayIconImg::from_rgba(rgba, 32, 32).ok();

    let window = WindowBuilder::new()
        .with_title("F1 2020 Pit-Wall Telemetry & AI Engineer")
        .with_inner_size(LogicalSize::new(1366.0, 780.0))
        .with_min_inner_size(LogicalSize::new(680.0, 560.0))
        .with_window_icon(win_icon)
        .build(&event_loop)?;

    let mut webview = WebViewBuilder::new()
        .with_url(&local_url)
        .build(&window)
        .ok();
    let mut window_visible = true;

    let tray_menu = Menu::new();
    let item_show = MenuItem::new("Show Pit-Wall Window", true, None);
    let item_full = MenuItem::new("Toggle Fullscreen", true, None);
    let item_hide = MenuItem::new("Hide to Tray (Low-RAM Mode)", true, None);
    let item_browser = MenuItem::new("Open Browser HUD", true, None);
    let item_exit = MenuItem::new("Exit Pit-Wall", true, None);
    let show_id = item_show.id().clone();
    let full_id = item_full.id().clone();
    let hide_id = item_hide.id().clone();
    let browser_id = item_browser.id().clone();
    let exit_id = item_exit.id().clone();

    let _ = tray_menu.append_items(&[
        &item_show,
        &item_full,
        &item_hide,
        &item_browser,
        &PredefinedMenuItem::separator(),
        &item_exit,
    ]);

    let udp_port = rt.config.read().map(|c| c.udp_port).unwrap_or(20777);
    let mut tray_builder = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip(format!("F1 2020 Pit-Wall (UDP :{udp_port} | HUD :{})", bound.port()));
    if let Some(ic) = tray_icon_img {
        tray_builder = tray_builder.with_icon(ic);
    }
    let _tray = tray_builder.build()?;

    let _keep_runtime = tokio_rt;
    let url_for_loop = local_url.clone();
    let rt_for_loop = Arc::clone(&rt);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        let hide_into_tray = |win: &tao::window::Window, wv: &mut Option<wry::WebView>, vis: &mut bool| {
            win.set_visible(false);
            *wv = None; // Drop WebView2 child renderer to free RAM (~15 MB residual footprint!)
            *vis = false;
        };

        let show_from_tray = |win: &tao::window::Window, wv: &mut Option<wry::WebView>, vis: &mut bool| {
            if wv.is_none() {
                *wv = WebViewBuilder::new().with_url(&url_for_loop).build(win).ok();
            }
            win.set_visible(true);
            win.set_focus();
            *vis = true;
        };

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                let tray_on_close = rt_for_loop
                    .config
                    .read()
                    .map(|c| c.features.low_ram_tray_on_close)
                    .unwrap_or(true);
                if tray_on_close {
                    hide_into_tray(&window, &mut webview, &mut window_visible);
                } else {
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UserEvent::HideToTray) => {
                if window.fullscreen().is_some() {
                    window.set_fullscreen(None);
                    rt_for_loop.set_fullscreen_state(false);
                }
                hide_into_tray(&window, &mut webview, &mut window_visible);
            }
            Event::UserEvent(UserEvent::SetFullscreen(target)) => {
                if !window_visible {
                    show_from_tray(&window, &mut webview, &mut window_visible);
                }
                let currently = window.fullscreen().is_some();
                let next = target.unwrap_or(!currently);
                window.set_fullscreen(if next { Some(Fullscreen::Borderless(None)) } else { None });
                rt_for_loop.set_fullscreen_state(next);
            }
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }))
            | Event::UserEvent(UserEvent::Tray(TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            })) => {
                if window_visible {
                    hide_into_tray(&window, &mut webview, &mut window_visible);
                } else {
                    show_from_tray(&window, &mut webview, &mut window_visible);
                }
            }
            Event::UserEvent(UserEvent::Menu(ev)) => {
                if ev.id == show_id {
                    show_from_tray(&window, &mut webview, &mut window_visible);
                } else if ev.id == full_id {
                    let next = window.fullscreen().is_none();
                    if !window_visible {
                        show_from_tray(&window, &mut webview, &mut window_visible);
                    }
                    window.set_fullscreen(if next { Some(Fullscreen::Borderless(None)) } else { None });
                    rt_for_loop.set_fullscreen_state(next);
                } else if ev.id == hide_id {
                    hide_into_tray(&window, &mut webview, &mut window_visible);
                } else if ev.id == browser_id {
                    open_default_browser(&url_for_loop);
                } else if ev.id == exit_id {
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
}
