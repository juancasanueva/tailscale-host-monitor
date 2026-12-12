//! Toast notifications in the top-right corner with autohide (replaces
//! gpui-kit's `window.push_notification(Notification::info(..).autohide(true))`).
//!
//! The app owns one `Entity<Toasts>`, renders it as the last child of its
//! root (the layer positions itself absolutely), and calls
//! `toasts.update(cx, |t, cx| t.push("Saved", cx))`.

use std::time::Duration;

use gpui::{Context, IntoElement, Render, SharedString, Window, div, prelude::*, px};

use crate::icon::{Icon, IconName};
use crate::theme::ActiveTheme as _;

/// How long a toast stays up.
pub const AUTOHIDE: Duration = Duration::from_secs(4);
/// Most toasts shown at once; older ones are dropped first.
pub const MAX_TOASTS: usize = 4;

/// Identifies one pushed toast.
pub type ToastId = u64;

/// One toast message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: ToastId,
    pub message: SharedString,
}

/// Toast bookkeeping without gpui: ids, order (oldest first) and the cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastQueue {
    next_id: ToastId,
    max: usize,
    items: Vec<Toast>,
}

impl Default for ToastQueue {
    fn default() -> Self {
        Self::with_max(MAX_TOASTS)
    }
}

impl ToastQueue {
    pub fn with_max(max: usize) -> Self {
        Self { next_id: 0, max: max.max(1), items: Vec::new() }
    }

    /// Add a toast (newest last), dropping the oldest beyond the cap.
    pub fn push(&mut self, message: impl Into<SharedString>) -> ToastId {
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(Toast { id, message: message.into() });
        let overflow = self.items.len().saturating_sub(self.max);
        self.items.drain(..overflow);
        id
    }

    /// Remove toast `id` (its autohide fired or it was closed); false when
    /// it is already gone.
    pub fn dismiss(&mut self, id: ToastId) -> bool {
        let before = self.items.len();
        self.items.retain(|t| t.id != id);
        self.items.len() != before
    }

    pub fn visible(&self) -> &[Toast] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// The toast layer view.
pub struct Toasts {
    queue: ToastQueue,
    autohide: Duration,
}

impl Default for Toasts {
    fn default() -> Self {
        Self { queue: ToastQueue::default(), autohide: AUTOHIDE }
    }
}

impl Toasts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Change how long new toasts stay up.
    pub fn with_autohide(mut self, autohide: Duration) -> Self {
        self.autohide = autohide;
        self
    }

    /// Show `message`; it hides itself after the autohide delay.
    pub fn push(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) -> ToastId {
        let id = self.queue.push(message);
        let delay = self.autohide;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| this.dismiss(id, cx)).ok();
        })
        .detach();
        cx.notify();
        id
    }

    /// Hide toast `id` now.
    pub fn dismiss(&mut self, id: ToastId, cx: &mut Context<Self>) {
        if self.queue.dismiss(id) {
            cx.notify();
        }
    }

    pub fn visible(&self) -> &[Toast] {
        self.queue.visible()
    }
}

impl Render for Toasts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let toasts: Vec<Toast> = self.queue.visible().to_vec();
        div()
            .absolute()
            .top(px(12.))
            .right(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(toasts.into_iter().map(|toast| {
                let id = toast.id;
                div()
                    .id(("thm-ui-toast", id))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(10.))
                    .w(px(340.))
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.control_border)
                    .bg(theme.surface)
                    .shadow_lg()
                    .text_size(theme.text_size)
                    .text_color(theme.foreground)
                    .child(Icon::new(IconName::Info).size(px(16.)).text_color(theme.accent).mt(px(1.)))
                    .child(div().flex_1().min_w_0().child(toast.message))
                    .child(
                        div()
                            .id(("thm-ui-toast-close", id))
                            .flex_none()
                            .p(px(2.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .child(Icon::new(IconName::Close).size(px(14.)).text_color(theme.subtle_foreground))
                            .on_click(cx.listener(move |this, _, _, cx| this.dismiss(id, cx))),
                    )
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::ToastQueue;

    #[test]
    fn pushes_get_increasing_ids_and_show_oldest_first() {
        let mut q = ToastQueue::default();
        assert!(q.is_empty());
        let a = q.push("a");
        let b = q.push("b");
        assert!(b > a);
        let messages: Vec<_> = q.visible().iter().map(|t| t.message.to_string()).collect();
        assert_eq!(messages, ["a", "b"]);
    }

    #[test]
    fn expiry_removes_only_that_toast_once() {
        let mut q = ToastQueue::default();
        let a = q.push("a");
        let b = q.push("b");
        assert!(q.dismiss(a));
        assert!(!q.dismiss(a), "a second autohide for the same toast is a no-op");
        assert_eq!(q.visible().iter().map(|t| t.id).collect::<Vec<_>>(), [b]);
        assert!(q.dismiss(b));
        assert!(q.is_empty());
    }

    #[test]
    fn the_cap_drops_the_oldest() {
        let mut q = ToastQueue::with_max(2);
        let a = q.push("a");
        q.push("b");
        q.push("c");
        let messages: Vec<_> = q.visible().iter().map(|t| t.message.to_string()).collect();
        assert_eq!(messages, ["b", "c"]);
        assert!(!q.dismiss(a), "dropped toast's timer finds nothing");
        assert_eq!(ToastQueue::with_max(0).push("x"), 0, "cap is at least one");
    }
}
