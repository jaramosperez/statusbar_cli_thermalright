//! Windows process helpers: no child processes during shutdown, no error popups from them.

use std::cell::Cell;

#[cfg(windows)]
const SM_SHUTTINGDOWN: i32 = 0x2000;
#[cfg(windows)]
const SEM_FAILCRITICALERRORS: u32 = 0x0001;
#[cfg(windows)]
const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetSystemMetrics(index: i32) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn SetErrorMode(mode: u32) -> u32;
    #[cfg(test)]
    fn GetErrorMode() -> u32;
}

thread_local! {
    static SIMULATED: Cell<bool> = const { Cell::new(false) };
}

/// True once Windows has started to shut down or restart. Processes started from then on
/// fail with 0xc0000142 and Windows shows a popup for each, so callers skip them.
pub fn shutting_down() -> bool {
    if SIMULATED.with(Cell::get) {
        return true;
    }
    #[cfg(windows)]
    {
        // SAFETY: plain Win32 query with no pointers.
        unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Child processes inherit this error mode: a child that cannot start fails silently
/// instead of showing a system popup.
pub fn quiet_child_errors() {
    #[cfg(windows)]
    // SAFETY: SetErrorMode only changes this process's error mode flags.
    unsafe {
        let old = SetErrorMode(0);
        SetErrorMode(old | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
}

/// Makes `shutting_down()` true on this thread until the guard is dropped (for tests).
#[doc(hidden)]
pub fn simulate_shutdown() -> SimulatedShutdown {
    SIMULATED.with(|s| s.set(true));
    SimulatedShutdown(())
}

#[doc(hidden)]
pub struct SimulatedShutdown(());

impl Drop for SimulatedShutdown {
    fn drop(&mut self) {
        SIMULATED.with(|s| s.set(false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_shutdown_is_per_thread_and_scoped() {
        assert!(!shutting_down());
        {
            let _guard = simulate_shutdown();
            assert!(shutting_down());
            assert!(!std::thread::spawn(shutting_down).join().unwrap());
        }
        assert!(!shutting_down());
    }

    #[cfg(windows)]
    #[test]
    fn child_error_popups_are_disabled() {
        quiet_child_errors();
        let mode = unsafe { GetErrorMode() };
        assert_eq!(mode & SEM_FAILCRITICALERRORS, SEM_FAILCRITICALERRORS);
        assert_eq!(mode & SEM_NOGPFAULTERRORBOX, SEM_NOGPFAULTERRORBOX);
    }
}
