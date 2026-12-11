//! Main-window identity and taskbar updates shared by Full and Lite.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_channel::{Receiver, Sender};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{ITaskbarList, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongW, GetWindowPlacement, GetWindowRect, IsIconic, IsWindow,
    LWA_ALPHA, PostMessageW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SetLayeredWindowAttributes, SetWindowLongW, SetWindowPlacement, SetWindowPos,
    ShowWindowAsync, SW_RESTORE, WINDOWPLACEMENT, WM_PAINT,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

// Store the address, rather than HWND's non-Send raw pointer. The window remains
// owned by eframe's UI thread; readers only use it with Win32 window APIs.
static MAIN_WINDOW: OnceLock<isize> = OnceLock::new();
static TASKBAR: OnceLock<Option<Sender<TaskbarUpdate>>> = OnceLock::new();
static TASKBAR_REQUESTED: AtomicU64 = AtomicU64::new(0);
static TASKBAR_COMPLETED: AtomicU64 = AtomicU64::new(0);
// Where the window was before it was parked off-screen to hide it.
static PARKED_FROM: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
const OFFSCREEN: i32 = -32000;

/// An opaque HWND swapchain bypasses DirectComposition for machines where the
/// transparent visual never appears. Keep the choice stable for every viewport.
pub fn safe_rendering() -> bool {
    static SAFE_RENDERING: OnceLock<bool> = OnceLock::new();
    *SAFE_RENDERING.get_or_init(|| std::env::args_os().any(|arg| arg == "--safe-rendering"))
}

struct TaskbarUpdate {
    address: isize,
    shown: bool,
    sequence: u64,
}

pub fn init(window: &impl HasWindowHandle) {
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        let _ = MAIN_WINDOW.set(handle.hwnd.get());
    }
    TASKBAR.get_or_init(start_taskbar_worker);
}

pub fn main_window() -> Option<HWND> {
    let hwnd = HWND(*MAIN_WINDOW.get()? as *mut _);
    unsafe { IsWindow(Some(hwnd)).as_bool().then_some(hwnd) }
}

/// Winit can replace extended styles when applying mouse passthrough. Reapply
/// the complete hidden state afterwards, and remove legacy window layering on
/// Show so a stale alpha-zero surface cannot cover the rendered client area.
pub fn apply_window_visibility(hwnd: HWND, hidden: bool) {
    unsafe {
        let away=(WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as i32;
        let style=GetWindowLongW(hwnd,GWL_EXSTYLE);
        if hidden {
            SetWindowLongW(hwnd,GWL_EXSTYLE,style | WS_EX_LAYERED.0 as i32 | away);
            let _=SetLayeredWindowAttributes(hwnd,COLORREF(0),0,LWA_ALPHA);
            // Layered alpha does not hide a DirectComposition surface, which leaves a
            // ghost of the window behind. Park it off-screen too (SW_HIDE crashes wgpu).
            let mut parked = PARKED_FROM.lock().unwrap_or_else(|e| e.into_inner());
            let mut rect = Default::default();
            if parked.is_none() && GetWindowRect(hwnd,&mut rect).is_ok() && rect.left > OFFSCREEN / 2 {
                *parked = Some((rect.left, rect.top));
                let _=SetWindowPos(hwnd,None,OFFSCREEN,OFFSCREEN,0,0,SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOZORDER);
            }
        } else {
            if let Some((x, y)) = PARKED_FROM.lock().unwrap_or_else(|e| e.into_inner()).take() {
                // The window is parked and then minimized, so Windows remembers the
                // off-screen spot as its restore position. SetWindowPos on a minimized
                // window only moves the icon, so fix the restore rect itself or it
                // un-minimizes off-screen.
                if IsIconic(hwnd).as_bool() {
                    let mut placement = WINDOWPLACEMENT {
                        length: size_of::<WINDOWPLACEMENT>() as u32,
                        ..Default::default()
                    };
                    if GetWindowPlacement(hwnd, &mut placement).is_ok() {
                        let r = placement.rcNormalPosition;
                        placement.rcNormalPosition = RECT {
                            left: x,
                            top: y,
                            right: x + (r.right - r.left),
                            bottom: y + (r.bottom - r.top),
                        };
                        let _ = SetWindowPlacement(hwnd, &placement);
                    }
                }
                let _=SetWindowPos(hwnd,None,x,y,0,0,SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOZORDER);
            }
            SetWindowLongW(hwnd,GWL_EXSTYLE,style & !away);
            let _=SetLayeredWindowAttributes(hwnd,COLORREF(0),255,LWA_ALPHA);
        }
        set_taskbar_button(hwnd,!hidden);
    }
}

/// Wake controls even when Windows suppresses paints for an alpha-zero window.
/// Its WS_VISIBLE flag remains set, so eframe's invisible-window fallback does
/// not apply. Post to the owning UI thread without revealing or activating it.
pub fn wake_ui(ctx: &eframe::egui::Context) {
    ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
    if let Some(hwnd) = main_window() {
        unsafe {
            if let Err(error) = post_control_wake(hwnd) {
                tracing::warn!(%error, "could not wake main window for a control request");
            }
        }
    }
}

/// Restore before asking eframe to consume a visibility command. A minimized
/// viewport can suppress redraws, so its UI callback cannot restore itself.
/// The hidden window stays transparent/parked until that callback shows it.
pub fn wake_for_visibility(ctx: &eframe::egui::Context) {
    if let Some(hwnd) = main_window() {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
        }
    }
    wake_ui(ctx);
}

unsafe fn post_control_wake(hwnd: HWND) -> windows::core::Result<()> {
    use windows::Win32::Graphics::Gdi::{RedrawWindow, RDW_INTERNALPAINT, RDW_INVALIDATE};
    unsafe {
        // Mark a real update region as well as posting the fallback paint.
        // Merely posting WM_PAINT can be consumed without a lasting redraw
        // when Winit is buffering events while the game owns the foreground.
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_INTERNALPAINT | RDW_INVALIDATE);
        PostMessageW(Some(hwnd), WM_PAINT, WPARAM(0), LPARAM(0))
    }
}

pub fn set_taskbar_button(hwnd: HWND, shown: bool) -> u64 {
    let sequence = TASKBAR_REQUESTED.fetch_add(1, Ordering::AcqRel) + 1;
    let update = TaskbarUpdate {
        address: hwnd.0 as isize,
        shown,
        sequence,
    };
    if !TASKBAR
        .get()
        .and_then(Option::as_ref)
        .is_some_and(|tx| tx.send(update).is_ok())
    {
        TASKBAR_COMPLETED.fetch_max(sequence, Ordering::Release);
    }
    sequence
}

pub fn completed_taskbar_request() -> u64 {
    TASKBAR_COMPLETED.load(Ordering::Acquire)
}

fn start_taskbar_worker() -> Option<Sender<TaskbarUpdate>> {
    let (tx, rx) = crossbeam_channel::unbounded();
    std::thread::Builder::new()
        .name("taskbar-updates".into())
        .spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                drop(rx);
                TASKBAR_COMPLETED
                    .fetch_max(TASKBAR_REQUESTED.load(Ordering::Acquire), Ordering::Release);
                tracing::warn!("could not initialize taskbar worker COM apartment");
                return;
            }
            {
                // Create and use the COM interface on this thread. Explorer can
                // stall these calls; visibility and focus must not wait for it.
                let mut list: Option<ITaskbarList> = None;
                taskbar_updates(rx, |update: TaskbarUpdate| {
                    let hwnd = HWND(update.address as *mut _);
                    if !IsWindow(Some(hwnd)).as_bool() {
                        TASKBAR_COMPLETED.fetch_max(update.sequence, Ordering::Release);
                        return;
                    }
                    if list.is_none() {
                        list = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
                            .ok()
                            .filter(|list: &ITaskbarList| list.HrInit().is_ok());
                    }
                    if let Some(taskbar) = &list {
                        let result = if update.shown {
                            taskbar.AddTab(hwnd)
                        } else {
                            taskbar.DeleteTab(hwnd)
                        };
                        if result.is_err() {
                            list = None;
                        }
                    }
                    TASKBAR_COMPLETED.fetch_max(update.sequence, Ordering::Release);
                });
            }
            CoUninitialize();
        })
        .ok()?;
    Some(tx)
}

fn taskbar_updates<T>(rx: Receiver<T>, mut apply: impl FnMut(T)) {
    while let Ok(update) = rx.recv() {
        // A slow shell must not replay obsolete states after rapid toggles.
        let latest = rx.try_iter().last().unwrap_or(update);
        apply(latest);
    }
}
