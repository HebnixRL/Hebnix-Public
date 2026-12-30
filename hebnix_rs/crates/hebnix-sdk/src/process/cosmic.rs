//! COSMIC (cosmic-comp) window list and control, over Wayland.
//!
//! cosmic-comp has no IPC socket. Windows are listed with
//! `ext_foreign_toplevel_list_v1`, their state and geometry come from
//! `zcosmic_toplevel_info_v1`, and `zcosmic_toplevel_manager_v1` acts on them.
//! XWayland windows (Rocket League under Proton) are listed too. None of these
//! say which process owns a window, so callers match on title and app id.
//!
//! One connection is kept and brought up to date with a roundtrip per query.

use std::sync::Mutex;

use cosmic_protocols::toplevel_info::v1::client::{
    zcosmic_toplevel_handle_v1::{self, ZcosmicToplevelHandleV1},
    zcosmic_toplevel_info_v1::{self, ZcosmicToplevelInfoV1},
};
use cosmic_protocols::toplevel_management::v1::client::zcosmic_toplevel_manager_v1::{
    self, ZcosmicToplevelManagerV1,
};
use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_output::WlOutput, wl_registry::WlRegistry, wl_seat::WlSeat,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1::{self, ExtWorkspaceGroupHandleV1},
    ext_workspace_handle_v1::{self, ExtWorkspaceHandleV1},
    ext_workspace_manager_v1::{self, ExtWorkspaceManagerV1},
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

/// (left, top, right, bottom) in the compositor's logical coordinates
pub(super) type Rect = (i32, i32, i32, i32);

pub(super) struct Window {
    pub title: String,
    pub app_id: String,
    pub focused: bool,
    pub rect: Option<Rect>,
}

struct Toplevel {
    handle: ExtForeignToplevelHandleV1,
    cosmic: Option<ZcosmicToplevelHandleV1>,
    title: String,
    app_id: String,
    focused: bool,
    /// per output: (output id, x, y, width, height), relative to that output
    geometry: Vec<(ObjectId, i32, i32, i32, i32)>,
    workspaces: Vec<ExtWorkspaceHandleV1>,
}

struct Output {
    proxy: WlOutput,
    position: (i32, i32),
    size: (i32, i32),
}

impl Output {
    fn rect(&self) -> Option<Rect> {
        let ((x, y), (w, h)) = (self.position, self.size);
        (w > 0 && h > 0).then_some((x, y, x + w, y + h))
    }
}

/// a workspace group: the screen it is on and the workspaces in it
struct Group {
    handle: ExtWorkspaceGroupHandleV1,
    output: Option<ObjectId>,
    workspaces: Vec<ExtWorkspaceHandleV1>,
}

#[derive(Default)]
struct State {
    info: Option<ZcosmicToplevelInfoV1>,
    toplevels: Vec<Toplevel>,
    outputs: Vec<Output>,
    groups: Vec<Group>,
    /// the workspaces being shown, one per screen
    active: Vec<ExtWorkspaceHandleV1>,
}

impl State {
    fn toplevel(&mut self, handle: &ExtForeignToplevelHandleV1) -> Option<&mut Toplevel> {
        self.toplevels.iter_mut().find(|t| &t.handle == handle)
    }

    fn rect_of(&self, toplevel: &Toplevel) -> Option<Rect> {
        toplevel.geometry.iter().find_map(|(output, x, y, w, h)| {
            let (ox, oy) = self.outputs.iter().find(|o| o.proxy.id() == *output)?.position;
            (*w > 0 && *h > 0).then_some((ox + x, oy + y, ox + x + w, oy + y + h))
        })
    }
}

struct Session {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    manager: ZcosmicToplevelManagerV1,
    seat: WlSeat,
}

impl Session {
    fn connect() -> Result<Self, Box<dyn std::error::Error>> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();

        // version 2 is where the cosmic handle is built from the ext one
        let info: ZcosmicToplevelInfoV1 = globals.bind(&qh, 2..=3, ())?;
        let manager: ZcosmicToplevelManagerV1 = globals.bind(&qh, 1..=4, ())?;
        let seat: WlSeat = globals.bind(&qh, 1..=1, ())?;
        let xdg_outputs: ZxdgOutputManagerV1 = globals.bind(&qh, 1..=3, ())?;
        // only needed to move our window to the game's workspace
        let _workspaces: Option<ExtWorkspaceManagerV1> = globals.bind(&qh, 1..=1, ()).ok();

        let mut state = State {
            info: Some(info),
            ..State::default()
        };
        globals.contents().with_list(|list| {
            for global in list.iter().filter(|g| g.interface == WlOutput::interface().name) {
                let proxy: WlOutput =
                    globals
                        .registry()
                        .bind(global.name, global.version.min(2), &qh, ());
                xdg_outputs.get_xdg_output(&proxy, &qh, proxy.id());
                state.outputs.push(Output {
                    proxy,
                    position: (0, 0),
                    size: (0, 0),
                });
            }
        });
        let _list: ExtForeignToplevelListV1 = globals.bind(&qh, 1..=1, ())?;

        // the window list, then each window's cosmic state
        for _ in 0..3 {
            queue.roundtrip(&mut state)?;
        }
        Ok(Self {
            conn,
            queue,
            state,
            manager,
            seat,
        })
    }
}

/// run `f` on an up to date session. None when the compositor can't be reached
/// or lacks the protocols.
fn with_session<T>(f: impl FnOnce(&mut Session) -> T) -> Option<T> {
    static SESSION: Mutex<Option<Session>> = Mutex::new(None);
    let mut guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if guard
        .as_mut()
        .is_some_and(|s| s.queue.roundtrip(&mut s.state).is_err())
    {
        *guard = None;
    }
    if guard.is_none() {
        match Session::connect() {
            Ok(session) => *guard = Some(session),
            Err(e) => {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| tracing::warn!("COSMIC window protocols unavailable: {e}"));
                return None;
            }
        }
    }
    guard.as_mut().map(f)
}

pub(super) fn windows() -> Option<Vec<Window>> {
    with_session(|s| {
        s.state
            .toplevels
            .iter()
            .map(|t| Window {
                title: t.title.clone(),
                app_id: t.app_id.clone(),
                focused: t.focused,
                rect: s.state.rect_of(t),
            })
            .collect()
    })
}

pub(super) fn outputs() -> Vec<Rect> {
    with_session(|s| s.state.outputs.iter().filter_map(Output::rect).collect())
        .unwrap_or_default()
}

/// When the first window `wanted` accepts is on a workspace no screen is showing,
/// move it to the one in use and focus it. False when it is already in view or
/// can't be moved.
pub(super) fn bring_here(wanted: impl Fn(&str, &str) -> bool, before: impl FnOnce()) -> bool {
    with_session(|s| {
        if s.manager.version() < zcosmic_toplevel_manager_v1::REQ_MOVE_TO_EXT_WORKSPACE_SINCE {
            return false;
        }
        let state = &s.state;
        let Some(own) = state.toplevels.iter().find(|t| wanted(&t.app_id, &t.title)) else {
            return false;
        };
        let Some(handle) = own.cosmic.as_ref() else {
            return false;
        };
        if own.workspaces.is_empty() || own.workspaces.iter().any(|w| state.active.contains(w)) {
            return false;
        }
        // the screen in use is the focused window's; on an empty workspace there is none
        let Some(here) = state
            .toplevels
            .iter()
            .filter(|t| t.focused)
            .find_map(|t| t.workspaces.iter().find(|w| state.active.contains(w)))
            .or_else(|| state.active.first())
        else {
            return false;
        };
        let Some(output) = state
            .groups
            .iter()
            .find(|g| g.workspaces.contains(here))
            .and_then(|g| g.output.as_ref())
            .and_then(|id| state.outputs.iter().find(|o| o.proxy.id() == *id))
            .or_else(|| state.outputs.first())
        else {
            return false;
        };
        before();
        s.manager.unset_minimized(handle);
        s.manager.move_to_ext_workspace(handle, here, &output.proxy);
        s.manager.activate(handle, &s.seat);
        s.conn.flush().is_ok()
    })
    .unwrap_or(false)
}

/// unminimize and focus the first window `wanted(app_id, title)` accepts.
/// With `beside`, first move it to the workspace of the first window that one
/// accepts, so activating it doesn't switch away from that window.
pub(super) fn activate(
    wanted: impl Fn(&str, &str) -> bool,
    beside: Option<&dyn Fn(&str, &str) -> bool>,
) -> bool {
    with_session(|s| {
        let Some(own) = s
            .state
            .toplevels
            .iter()
            .find(|t| wanted(&t.app_id, &t.title))
        else {
            return false;
        };
        let Some(handle) = own.cosmic.as_ref() else {
            return false;
        };
        s.manager.unset_minimized(handle);

        let target = beside.and_then(|beside| {
            s.state
                .toplevels
                .iter()
                .find(|t| beside(&t.app_id, &t.title))
        });
        if let Some(target) = target
            && let Some(workspace) = target.workspaces.first()
            && !own.workspaces.contains(workspace)
            && s.manager.version() >= zcosmic_toplevel_manager_v1::REQ_MOVE_TO_EXT_WORKSPACE_SINCE
            && let Some(output) = target
                .geometry
                .first()
                .and_then(|g| s.state.outputs.iter().find(|o| o.proxy.id() == g.0))
        {
            s.manager
                .move_to_ext_workspace(handle, workspace, &output.proxy);
        }

        s.manager.activate(handle, &s.seat);
        s.conn.flush().is_ok()
    })
    .unwrap_or(false)
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            let cosmic = state
                .info
                .as_ref()
                .map(|info| info.get_cosmic_toplevel(&toplevel, qh, toplevel.clone()));
            state.toplevels.push(Toplevel {
                handle: toplevel,
                cosmic,
                title: String::new(),
                app_id: String::new(),
                focused: false,
                geometry: Vec::new(),
                workspaces: Vec::new(),
            });
        }
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event;
        match event {
            Event::Title { title } => {
                if let Some(t) = state.toplevel(handle) {
                    t.title = title;
                }
            }
            Event::AppId { app_id } => {
                if let Some(t) = state.toplevel(handle) {
                    t.app_id = app_id;
                }
            }
            Event::Closed => {
                if let Some(index) = state.toplevels.iter().position(|t| &t.handle == handle) {
                    let gone = state.toplevels.remove(index);
                    if let Some(cosmic) = gone.cosmic {
                        cosmic.destroy();
                    }
                    gone.handle.destroy();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZcosmicToplevelHandleV1, ExtForeignToplevelHandleV1> for State {
    fn event(
        state: &mut Self,
        _: &ZcosmicToplevelHandleV1,
        event: zcosmic_toplevel_handle_v1::Event,
        handle: &ExtForeignToplevelHandleV1,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zcosmic_toplevel_handle_v1::Event;
        let Some(toplevel) = state.toplevel(handle) else {
            return;
        };
        match event {
            Event::State { state: flags } => {
                let activated = zcosmic_toplevel_handle_v1::State::Activated as u32;
                toplevel.focused = flags
                    .chunks_exact(4)
                    .any(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) == activated);
            }
            Event::Geometry {
                output,
                x,
                y,
                width,
                height,
            } => {
                let id = output.id();
                toplevel.geometry.retain(|g| g.0 != id);
                toplevel.geometry.push((id, x, y, width, height));
            }
            Event::OutputLeave { output } => {
                let id = output.id();
                toplevel.geometry.retain(|g| g.0 != id);
            }
            Event::ExtWorkspaceEnter { workspace } => toplevel.workspaces.push(workspace),
            Event::ExtWorkspaceLeave { workspace } => {
                toplevel.workspaces.retain(|w| w != &workspace);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputV1, ObjectId> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.iter_mut().find(|o| o.proxy.id() == *id) else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => output.position = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => output.size = (width, height),
            _ => {}
        }
    }
}

impl Dispatch<ExtWorkspaceManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtWorkspaceManagerV1,
        _: ext_workspace_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(State, ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ZcosmicToplevelInfoV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZcosmicToplevelInfoV1,
        _: zcosmic_toplevel_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

}

wayland_client::delegate_noop!(State: ignore ZcosmicToplevelManagerV1);
wayland_client::delegate_noop!(State: ignore WlSeat);
wayland_client::delegate_noop!(State: ignore WlOutput);
wayland_client::delegate_noop!(State: ignore ZxdgOutputManagerV1);
impl Dispatch<ExtWorkspaceGroupHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtWorkspaceGroupHandleV1,
        event: ext_workspace_group_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_workspace_group_handle_v1::Event;
        let at = state.groups.iter().position(|g| &g.handle == handle).unwrap_or_else(|| {
            state.groups.push(Group { handle: handle.clone(), output: None, workspaces: Vec::new() });
            state.groups.len() - 1
        });
        let group = &mut state.groups[at];
        match event {
            Event::OutputEnter { output } => group.output = Some(output.id()),
            Event::OutputLeave { .. } => group.output = None,
            Event::WorkspaceEnter { workspace } => group.workspaces.push(workspace),
            Event::WorkspaceLeave { workspace } => group.workspaces.retain(|w| w != &workspace),
            Event::Removed => {
                state.groups.remove(at);
                handle.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtWorkspaceHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        workspace: &ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_workspace_handle_v1::Event::State { state: WEnum::Value(flags) } => {
                state.active.retain(|w| w != workspace);
                if flags.contains(ext_workspace_handle_v1::State::Active) {
                    state.active.push(workspace.clone());
                }
            }
            // a removed workspace sends no leave for the windows that were on it
            ext_workspace_handle_v1::Event::Removed => {
                for toplevel in &mut state.toplevels {
                    toplevel.workspaces.retain(|w| w != workspace);
                }
                state.active.retain(|w| w != workspace);
                for group in &mut state.groups {
                    group.workspaces.retain(|w| w != workspace);
                }
                workspace.destroy();
            }
            _ => {}
        }
    }
}
