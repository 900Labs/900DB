//! A renderer may settle only a current, native-initiated shutdown. The
//! channel carries a request number, never SQL or a choice of native action.
use std::sync::Mutex;
use tauri::{ipc::Channel, AppHandle, Manager, WindowEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Close,
    Quit,
}

// Shared with the AppKit bridge in quit.m.
#[repr(u8)]
#[derive(PartialEq, Eq)]
enum Decision {
    Proceed = 0,
    Wait = 1,
    Refuse = 2,
}

#[derive(Debug, PartialEq, Eq)]
enum Resolution {
    KeepEditing,
    Close,
    ReplyToQuit(bool),
}

#[derive(Default)]
struct Requests {
    generation: u32,
    pending: Option<Action>,
}

impl Requests {
    fn request(&mut self, action: Action) -> u32 {
        if self.pending.is_none() {
            self.generation = self.generation.wrapping_add(1).max(1);
        }
        // Quit includes the help window. A second Close must not downgrade it.
        if self.pending != Some(Action::Quit) {
            self.pending = Some(action);
        }
        self.generation
    }

    fn settle(&mut self, token: u32, allow: bool) -> Result<Resolution, &'static str> {
        if token != self.generation {
            return Err("Shutdown request expired.");
        }
        let action = self.pending.take().ok_or("No pending shutdown.")?;
        Ok(match (action, allow) {
            (Action::Quit, _) => Resolution::ReplyToQuit(allow),
            (Action::Close, true) => Resolution::Close,
            (Action::Close, false) => Resolution::KeepEditing,
        })
    }
}

#[derive(Default)]
pub(crate) struct Guard {
    channel: Option<Channel<u32>>,
    requests: Requests,
}

pub(crate) type State = Mutex<Guard>;

/// Subscribe from the main WebView before mounting its editor.
#[tauri::command]
pub(crate) fn watch_draft_shutdown(
    state: tauri::State<'_, State>,
    channel: Channel<u32>,
) -> Result<(), &'static str> {
    let mut guard = state.lock().map_err(|_| "Draft protection unavailable.")?;
    // A reloaded main WebView must never inherit an older document's approval.
    let pending = guard.requests.pending.take();
    let previous = guard.channel.replace(channel);
    drop(guard);
    drop(previous);
    if pending == Some(Action::Quit) {
        reply_to_quit(false);
    }
    Ok(())
}

/// The renderer cannot supply a window label, exit code or type of action.
#[tauri::command]
pub(crate) fn resolve_draft_shutdown(
    app: AppHandle,
    token: u32,
    allow: bool,
) -> Result<(), &'static str> {
    let action = app
        .state::<State>()
        .lock()
        .map_err(|_| "Draft protection unavailable.")?
        .requests
        .settle(token, allow)?;
    // No lock across window events. Destroy bypasses CloseRequested only
    // after a positive answer to the corresponding native request.
    match action {
        Resolution::ReplyToQuit(accepted) => reply_to_quit(accepted),
        Resolution::Close => app
            .get_webview_window("main")
            .ok_or("Window unavailable.")?
            .destroy()
            .map_err(|_| "Could not close the window.")?,
        Resolution::KeepEditing => (),
    }
    Ok(())
}

// Only AppKit creates Quit requests. It must receive a reply even on cancel.
fn reply_to_quit(allow: bool) {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn db900_reply_quit(allow: bool);
        }
        // SAFETY: the single-use token settled a deferred native Quit.
        // The bridge dispatches onto the main thread if necessary.
        unsafe { db900_reply_quit(allow) }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = allow;
}

fn request(app: &AppHandle, action: Action) -> Decision {
    let Some(main) = app.get_webview_window("main") else {
        return Decision::Proceed;
    };
    let state = app.state::<State>();
    let (channel, token, previous) = {
        let Ok(mut guard) = state.lock() else {
            return Decision::Refuse;
        };
        // Before the renderer subscribes, the editor has not mounted.
        let Some(channel) = guard.channel.clone() else {
            return Decision::Proceed;
        };
        let previous = guard.requests.pending;
        (channel, guard.requests.request(action), previous)
    };
    if action == Action::Quit {
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
    if channel.send(token).is_err() {
        // Never leave AppKit awaiting a reply that cannot arrive. Preserve
        // a previous request if this was a duplicate or an attempted upgrade.
        if let Ok(mut guard) = state.lock() {
            if guard.requests.generation == token && guard.requests.pending.is_some() {
                guard.requests.pending = previous;
            }
        }
        return Decision::Refuse;
    }
    Decision::Wait
}

pub(crate) fn window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    match event {
        WindowEvent::CloseRequested { api, .. }
            if request(window.app_handle(), Action::Close) != Decision::Proceed =>
        {
            api.prevent_close();
        }
        WindowEvent::Destroyed => {
            // Help can remain open after the editor closes. Release the
            // channel outside the lock and retire any outstanding reply.
            let state = window.state::<State>();
            let previous = state
                .lock()
                .ok()
                .map(|mut guard| (guard.requests.pending.take(), guard.channel.take()));
            if matches!(previous, Some((Some(Action::Quit), _))) {
                reply_to_quit(false);
            }
        }
        _ => {}
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod macos {
    use super::*;
    use std::sync::OnceLock;

    static APP: OnceLock<AppHandle> = OnceLock::new();

    extern "C" fn begin_quit() -> u8 {
        APP.get()
            .map_or(Decision::Refuse, |app| request(app, Action::Quit)) as u8
    }

    pub(crate) fn install(app: &AppHandle) -> Result<(), &'static str> {
        unsafe extern "C" {
            fn db900_install_quit_guard(callback: extern "C" fn() -> u8) -> bool;
        }
        APP.set(app.clone())
            .map_err(|_| "Quit guard already installed.")?;
        // SAFETY: called once in Tauri setup on the AppKit main thread.
        // The function pointer has static lifetime and takes no borrowed data.
        if unsafe { db900_install_quit_guard(begin_quit) } {
            Ok(())
        } else {
            Err("Could not install the macOS quit guard.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_cannot_initiate_shutdown_or_replay_a_reply() {
        let mut requests = Requests::default();
        assert!(requests.settle(0, true).is_err());
        let first = requests.request(Action::Close);
        assert!(requests.settle(first + 1, true).is_err());
        assert_eq!(requests.settle(first, true), Ok(Resolution::Close));
        assert!(requests.settle(first, true).is_err());
    }

    #[test]
    fn cancel_then_retry_rejects_stale_approval() {
        let mut requests = Requests::default();
        let first = requests.request(Action::Quit);
        assert_eq!(
            requests.settle(first, false),
            Ok(Resolution::ReplyToQuit(false))
        );
        let next = requests.request(Action::Close);
        assert_ne!(first, next);
        assert!(requests.settle(first, true).is_err());
        assert_eq!(requests.settle(next, true), Ok(Resolution::Close));
    }

    #[test]
    fn cancelling_close_does_not_answer_an_appkit_quit() {
        let mut requests = Requests::default();
        let token = requests.request(Action::Close);
        assert_eq!(requests.settle(token, false), Ok(Resolution::KeepEditing));
        assert!(requests.settle(token, true).is_err());
    }

    #[test]
    fn repeated_requests_share_one_decision_and_quit_wins() {
        let mut requests = Requests::default();
        let token = requests.request(Action::Close);
        for action in [Action::Close, Action::Quit, Action::Close] {
            assert_eq!(requests.request(action), token);
        }
        assert_eq!(
            requests.settle(token, true),
            Ok(Resolution::ReplyToQuit(true))
        );
        assert!(requests.settle(token, true).is_err());
    }
}
