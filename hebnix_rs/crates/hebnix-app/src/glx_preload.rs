//! Hebnix links WebKit, which brings in the GL dispatcher (libGLX) before `main`. With
//! `__GLX_VENDOR_LIBRARY_NAME` set, as NVIDIA sessions do, that loads the whole vendor
//! driver straight away, even though the window is drawn on the CPU. So the process starts
//! itself again without the variable, then puts it back for OpenGL and for launched games.

use std::ffi::OsString;
use std::os::unix::process::CommandExt as _;

const VENDOR: &str = "__GLX_VENDOR_LIBRARY_NAME";
const HIDDEN: &str = "HEBNIX_HIDDEN_GLX_VENDOR";

#[derive(Debug, PartialEq)]
enum Step {
    /// start again with the vendor moved out of the way
    Restart(OsString),
    /// this is the restarted process: put the vendor back
    Restore(OsString),
    Carry,
}

fn step(vendor: Option<OsString>, hidden: Option<OsString>) -> Step {
    match (vendor, hidden) {
        (_, Some(hidden)) => Step::Restore(hidden),
        (Some(vendor), None) => Step::Restart(vendor),
        (None, None) => Step::Carry,
    }
}

/// Call first in `main`, while there is only one thread.
pub fn hide_from_loader() {
    match step(std::env::var_os(VENDOR), std::env::var_os(HIDDEN)) {
        Step::Restart(vendor) => {
            let Ok(exe) = std::env::current_exe() else { return };
            let mut args = std::env::args_os();
            let mut command = std::process::Command::new(exe);
            if let Some(name) = args.next() {
                command.arg0(name);
            }
            // only comes back when it could not start, and then this process carries on
            let _ = command.args(args).env_remove(VENDOR).env(HIDDEN, vendor).exec();
        }
        // SAFETY: called before any thread is started
        Step::Restore(vendor) => unsafe {
            std::env::set_var(VENDOR, vendor);
            std::env::remove_var(HIDDEN);
        },
        Step::Carry => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(value: &str) -> Option<OsString> {
        Some(value.into())
    }

    #[test]
    fn restarts_once_then_puts_the_vendor_back() {
        assert_eq!(step(some("nvidia"), None), Step::Restart("nvidia".into()));
        assert_eq!(step(None, some("nvidia")), Step::Restore("nvidia".into()));
        assert_eq!(step(None, None), Step::Carry);
    }

    /// Never a restart loop, even if something sets the vendor again.
    #[test]
    fn a_restarted_process_does_not_restart_again() {
        assert_eq!(step(some("mesa"), some("nvidia")), Step::Restore("nvidia".into()));
    }
}
