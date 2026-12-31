//! Windows owns the main thread. Tokio workers run the loopback server and market feed.
use std::path::Path;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    platform::run_return::EventLoopExtRunReturn,
    window::WindowBuilder,
};
use wry::{WebContext, WebViewBuilder};

const HOME: &str = "http://127.0.0.1:8765/";

pub fn run(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut events = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Trading Terminal  •  Paper trading")
        .with_inner_size(LogicalSize::new(1450.0, 925.0))
        .with_min_inner_size(LogicalSize::new(720.0, 540.0))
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
