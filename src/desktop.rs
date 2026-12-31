//! Windows owns the main thread. Tokio workers run the loopback server and market feed.
use std::path::Path;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    platform::run_return::EventLoopExtRunReturn,
    window::{Icon, WindowBuilder},
};
use wry::{WebContext, WebViewBuilder};

const HOME: &str = "http://127.0.0.1:8765/";

// Use the same three slashes as the workspace mark for the window and taskbar.
fn window_icon() -> Option<Icon> {
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            let diagonal = x * 7 + y * 4;
            let color: [u8; 4] = if (7..52).contains(&y) && (178..270).contains(&diagonal) {
                [161, 149, 255, 255]
            } else if (7..57).contains(&y) && (323..415).contains(&diagonal) {
                [120, 101, 247, 255]
            } else if y >= 36 && y < 57 && (470..550).contains(&diagonal) && x < 63 {
                [67, 226, 189, 255]
            } else {
                [0, 0, 0, 0]
            };
            rgba.extend_from_slice(&color);
        }
    }
    Icon::from_rgba(rgba, 64, 64).ok()
}

pub fn run(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut events = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Trading Terminal  •  Paper trading")
        .with_inner_size(LogicalSize::new(1450.0, 925.0))
        .with_min_inner_size(LogicalSize::new(720.0, 540.0))
        .with_window_icon(window_icon())
        .with_maximized(true)
        .build(&events)?;
    let mut context = WebContext::new(Some(dir.join("WebView2")));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(HOME)
        .with_navigation_handler(|url| url == HOME)
        .build(&window)?;
    // Release WebView2 while the native window is still alive. Events generated
    // by disposal must not put the event loop back to sleep.
    let mut view = Some(view);
    let mut closing = false;
    events.run_return(|event, _, flow| {
        if matches!(event, Event::WindowEvent {
            event: WindowEvent::CloseRequested | WindowEvent::Destroyed, ..
        }) {
            closing = true;
            window.set_visible(false);
            drop(view.take());
        }
        *flow = if closing { ControlFlow::Exit } else { ControlFlow::Wait };
    });
    Ok(())
}

// A GUI build has no console. Keep startup failures visible on double click.
pub fn show_error(detail: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: isize, text: *const u16, title: *const u16, style: u32) -> i32;
    }
    let text = format!("Could not start Trading Terminal.\n\n{detail}\n\nClose any other terminal on port 8765 and check that Microsoft Edge WebView2 Runtime is installed.\0");
    let message: Vec<_> = text.encode_utf16().collect();
    let title: Vec<_> = "Trading Terminal\0".encode_utf16().collect();
    // SAFETY: both buffers are NUL-terminated and live through the synchronous call.
    unsafe { MessageBoxW(0, message.as_ptr(), title.as_ptr(), 0x10); }
}
