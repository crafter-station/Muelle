//! Reads, dismisses and clears active Windows toast notifications via
//! `UserNotificationListener` (documented WinRT API). No polling: fetched when
//! the Notification Center popover opens or the user clicks Clear / Dismiss.

use std::sync::mpsc;
use std::time::Duration;

use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
use windows::core::RuntimeType;
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

fn wait_op<T: RuntimeType>(op: IAsyncOperation<T>, timeout: Duration) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = tx.send(());
        Ok(())
    }))
    .ok()?;
    match rx.recv_timeout(timeout) {
        Ok(()) => op.GetResults().ok(),
        Err(_) => {
            let _ = op.Cancel();
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessState {
    Allowed,
    Denied,
    Unspecified,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastItem {
    pub id: u32,
    pub app_name: String,
    pub title: String,
    pub body: String,
    /// Unix epoch seconds.
    pub timestamp: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationSnapshot {
    pub access: AccessState,
    pub items: Vec<ToastItem>,
    pub error: Option<String>,
}

impl Default for NotificationSnapshot {
    fn default() -> Self {
        Self {
            access: AccessState::Unavailable,
            items: Vec::new(),
            error: None,
        }
    }
}

fn map_access(status: UserNotificationListenerAccessStatus) -> AccessState {
    match status {
        UserNotificationListenerAccessStatus::Allowed => AccessState::Allowed,
        UserNotificationListenerAccessStatus::Denied => AccessState::Denied,
        _ => AccessState::Unspecified,
    }
}

fn filetime_ticks_to_unix_seconds(winrt_ticks: i64) -> i64 {
    // WinRT `DateTime.UniversalTime` is 100-ns intervals since 1601-01-01 UTC.
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    (winrt_ticks / 10_000_000).saturating_sub(EPOCH_DIFF_SECS)
}

/// Fetches the current access status and active Windows toast notifications.
#[must_use]
pub fn snapshot() -> NotificationSnapshot {
    let Ok(listener) = UserNotificationListener::Current() else {
        return NotificationSnapshot::default();
    };
    let access = listener
        .GetAccessStatus()
        .map_or(AccessState::Unavailable, map_access);
    if access != AccessState::Allowed {
        return NotificationSnapshot {
            access,
            items: Vec::new(),
            error: None,
        };
    }

    let Some(list) = listener
        .GetNotificationsAsync(NotificationKinds::Toast)
        .ok()
        .and_then(|op| wait_op(op, Duration::from_secs(4)))
    else {
        return NotificationSnapshot {
            access,
            items: Vec::new(),
            error: Some("Could not read Windows notifications".into()),
        };
    };

    let generic_binding = KnownNotificationBindings::ToastGeneric().ok();
    let mut items = Vec::new();
    for notif in &list {
        let Ok(id) = notif.Id() else {
            continue;
        };
        let app_name = notif
            .AppInfo()
            .and_then(|info| info.DisplayInfo())
            .and_then(|di| di.DisplayName())
            .map(|s| s.to_string_lossy().trim().to_owned())
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Windows".into());
        let timestamp = notif
            .CreationTime()
            .map(|dt| filetime_ticks_to_unix_seconds(dt.UniversalTime))
            .unwrap_or(0);

        let mut title = String::new();
        let mut body_lines: Vec<String> = Vec::new();
        if let Some(binding_name) = &generic_binding
            && let Ok(inner) = notif.Notification()
            && let Ok(visual) = inner.Visual()
            && let Ok(binding) = visual.GetBinding(binding_name)
            && let Ok(elements) = binding.GetTextElements()
        {
            for (idx, elem) in (&elements).into_iter().enumerate() {
                let Ok(text) = elem.Text() else {
                    continue;
                };
                let line = text.to_string_lossy().trim().to_owned();
                if line.is_empty() {
                    continue;
                }
                if idx == 0 && title.is_empty() {
                    title = line;
                } else {
                    body_lines.push(line);
                }
            }
        }
        if title.is_empty() && body_lines.is_empty() {
            title = app_name.clone();
        }
        items.push(ToastItem {
            id,
            app_name,
            title,
            body: body_lines.join(" — "),
            timestamp,
        });
    }

    // Newest first, just like macOS Notification Center.
    items.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| b.id.cmp(&a.id)));
    NotificationSnapshot {
        access,
        items,
        error: None,
    }
}

/// Prompts Windows for notification listener access (must only be called in
/// response to an explicit user click).
pub fn request_access() -> AccessState {
    let Ok(listener) = UserNotificationListener::Current() else {
        return AccessState::Unavailable;
    };
    listener
        .RequestAccessAsync()
        .ok()
        .and_then(|op| wait_op(op, Duration::from_secs(30)))
        .map_or(AccessState::Unavailable, map_access)
}

/// Removes a single toast notification from Windows Notification Center.
pub fn dismiss(id: u32) -> bool {
    UserNotificationListener::Current()
        .is_ok_and(|listener| listener.RemoveNotification(id).is_ok())
}

/// Clears all active toast notifications from Windows Notification Center.
pub fn clear_all() -> bool {
    UserNotificationListener::Current().is_ok_and(|listener| listener.ClearNotifications().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_winrt_ticks_to_unix_epoch() {
        // 2027-01-02T00:00:00Z = 1798848000 unix seconds.
        let unix = 1_798_848_000i64;
        let ticks = (unix + 11_644_473_600i64) * 10_000_000i64;
        assert_eq!(filetime_ticks_to_unix_seconds(ticks), unix);
    }
}
