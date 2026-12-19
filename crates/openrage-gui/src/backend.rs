//! Which window system the window is opened on.
//!
//! winit 0.30 delivers files dropped from other applications on X11, Windows and macOS, but not on Wayland. In a
//! Wayland session the window is opened on Wayland all the same, as every other application's is. The setting
//! "Open the window on X11" (`x11_for_drops` in the settings, or `OPENRAGE_X11=1`) opens it on X11 instead, where
//! a Wayland session also runs an X server (XWayland): drops arrive there, at the price of X11's scaling.

/// What the environment and the settings say about the session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Session {
    /// `WAYLAND_DISPLAY`
    pub wayland: Option<String>,
    /// `DISPLAY`
    pub x11: Option<String>,
    /// `SLINT_BACKEND`: the user chose a backend, so nothing is changed.
    pub slint_backend: Option<String>,
    /// X11 was asked for: the setting, or `OPENRAGE_X11` set to something other than `0`.
    pub asked: bool,
}

impl Session {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn from_env(setting: bool) -> Self {
        let var = |name: &str| std::env::var(name).ok();
        let by_env = var("OPENRAGE_X11").is_some_and(|v| !v.is_empty() && v != "0");
        Self {
            wayland: var("WAYLAND_DISPLAY"),
            x11: var("DISPLAY"),
            slint_backend: var("SLINT_BACKEND"),
            asked: setting || by_env,
        }
    }

    /// True if files dropped from other applications will not arrive: a Wayland session whose window is not on X11.
    pub(crate) fn misses_drops(&self) -> bool {
        self.wayland.as_deref().is_some_and(|s| !s.is_empty()) && !self.wants_x11()
    }

    /// True if the window should be opened on X11 although the session is Wayland.
    pub(crate) fn wants_x11(&self) -> bool {
        let set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.is_empty());
        self.asked && set(&self.wayland) && set(&self.x11) && !set(&self.slint_backend)
    }
}

/// Whether this session loses files dropped from other applications (see [`Session::misses_drops`]).
pub(crate) fn drops_missing(setting: bool) -> bool {
    cfg!(target_os = "linux") && Session::from_env(setting).misses_drops()
}

/// True where the choice exists: a window system without file drops beside one with them.
pub(crate) fn offers_x11() -> bool {
    cfg!(target_os = "linux")
}

/// Opens the window on X11 in a Wayland session with XWayland, if `setting` (or the environment) asks for it,
/// so that dropped files arrive. Must run before the first window is built. If X11 cannot be reached, the
/// default backend is used.
#[cfg(target_os = "linux")]
pub(crate) fn prefer_file_drops(setting: bool) {
    use slint::winit_030::winit::platform::x11::EventLoopBuilderExtX11;
    if !Session::from_env(setting).wants_x11() {
        return;
    }
    let mut builder = slint::winit_030::winit::event_loop::EventLoop::with_user_event();
    builder.with_x11();
    if let Err(e) = slint::BackendSelector::new().with_winit_event_loop_builder(builder).select() {
        log::warn!("X11 backend: {e}; using the default, files dropped from other applications will not arrive");
        return;
    }
    log::info!("Window system: X11 in a Wayland session, as asked for");
}

/// Only Linux has a window system without file drops.
#[cfg(not(target_os = "linux"))]
pub(crate) fn prefer_file_drops(_setting: bool) {}

#[cfg(test)]
mod tests {
    use super::Session;

    #[test]
    fn drops_are_missed_only_on_a_wayland_window() {
        let some = |v: &str| Some(v.to_owned());
        let wayland = Session { wayland: some("wayland-0"), x11: some(":0"), ..Session::default() };
        assert!(wayland.misses_drops());
        assert!(!Session { asked: true, ..wayland.clone() }.misses_drops());
        assert!(!Session { x11: some(":0"), ..Session::default() }.misses_drops());
    }

    fn session(wayland: &str, x11: &str) -> Session {
        let some = |s: &str| Some(s.to_owned());
        Session { wayland: some(wayland), x11: some(x11), asked: true, ..Session::default() }
    }

    #[test]
    fn wayland_stays_wayland_unless_x11_is_asked_for() {
        assert!(!Session { asked: false, ..session("wayland-1", ":0") }.wants_x11());
        assert!(session("wayland-1", ":0").wants_x11());
    }

    #[test]
    fn asking_changes_nothing_without_both_window_systems() {
        assert!(!session("wayland-1", "").wants_x11());
        assert!(!session("", ":0").wants_x11());
        assert!(!Session { asked: true, ..Session::default() }.wants_x11());
    }

    #[test]
    fn a_chosen_backend_is_respected() {
        let s = Session { slint_backend: Some("winit-software".to_owned()), ..session("wayland-1", ":0") };
        assert!(!s.wants_x11());
        let empty = Session { slint_backend: Some(String::new()), ..session("wayland-1", ":0") };
        assert!(empty.wants_x11());
    }
}
