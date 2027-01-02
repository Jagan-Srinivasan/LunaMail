//! Desktop notifications. Clicking a notification opens the related email.
//! Linux uses the freedesktop notification D-Bus service (notify-rust with zbus);
//! Windows uses WinRT toasts through tauri-winrt-notification.

use tokio::sync::mpsc::UnboundedSender;
use crate::worker::TrayAction;

/// Settings "test" button: reports why a notification could not be shown.
pub fn test() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    return notify_rust::Notification::new().appname("LunaMail").summary("LunaMail test")
        .body("Desktop notifications are working.").icon("lunamail").show()
        .map(|_| ()).map_err(|e| e.to_string());
    #[cfg(target_os = "windows")]
    return tauri_winrt_notification::Toast::new(tauri_winrt_notification::Toast::POWERSHELL_APP_ID)
        .title("LunaMail test").text1("Desktop notifications are working.")
        .show().map_err(|e| e.to_string());
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    Err("not supported on this system".into())
}

/// Shows a notification and calls the tray action channel when it is clicked.
pub fn notify_mail(
    account_id: &str,
    thread_id: &str,
    from: &str,
    subject: &str,
    snippet: &str,
    actions: UnboundedSender<TrayAction>,
) {
    let account = account_id.to_string();
    let thread = thread_id.to_string();
    let actions_for_click = actions.clone();
    let account_for_click = account.clone();
    let thread_for_click = thread.clone();
    let on_click = move || {
        let _ = actions_for_click.send(TrayAction::OpenThread {
            account_id: account_for_click.clone(),
            thread_id: thread_for_click.clone(),
        });
    };
    let actions_for_read = actions;
    let account_for_read = account_id.to_string();
    let thread_for_read = thread_id.to_string();
    let on_mark_read = move || {
        let _ = actions_for_read.send(TrayAction::MarkRead {
            account_id: account_for_read.clone(),
            thread_id: thread_for_read.clone(),
        });
    };

    #[cfg(target_os = "linux")]
    {
        let title = if from.trim().is_empty() {
            subject.to_string()
        } else {
            format!("{from} — {subject}")
        };
        let body = snippet.to_string();
        let mut notification = notify_rust::Notification::new();
        notification
            .appname("LunaMail")
            .summary(&title)
            .body(&body)
            .icon("lunamail")
            .action("default", "Open")
            .action("mark_read", "Mark as read")
            .timeout(notify_rust::Timeout::Milliseconds(8000));
        match notification.show() {
            Ok(handle) => {
                // wait_for_action blocks until the user clicks or closes the toast.
                std::thread::spawn(move || {
                    handle.wait_for_action(|action| {
                        if action == "default" {
                            on_click();
                        } else if action == "mark_read" {
                            on_mark_read();
                        }
                    });
                });
            }
            Err(_) => {
                // A missing notification daemon must not affect mail sync.
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        use tauri_winrt_notification::Toast;
        let title = format!("{from} — {subject}");
        let toast = Toast::new(Toast::POWERSHELL_APP_ID)
            .title("LunaMail")
            .text1(&title)
            .text2(snippet)
            .add_button("Mark as read", "mark_read")
            .add_button("Hide", "hide");
        let _ = toast
            .on_activated(move |action| {
                match action.as_deref() {
                    Some("mark_read") => on_mark_read(),
                    Some("hide") => {}
                    _ => on_click(),
                }
                Ok(())
            })
            .show();
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (account_id, thread_id, from, subject, snippet, actions);
    }
}
