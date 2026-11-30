use open_gpui::{App, FocusHandle, Window};

pub(super) struct FocusArbiter {
    handle: FocusHandle,
    pre_bubble_focus_rev: u64,
}

impl FocusArbiter {
    pub(super) fn new(handle: FocusHandle) -> Self {
        Self {
            handle,
            pre_bubble_focus_rev: 0,
        }
    }

    pub(super) fn handle(&self) -> &FocusHandle {
        &self.handle
    }

    pub(super) fn record_capture_revision(&mut self, window: &Window) {
        self.pre_bubble_focus_rev = window.focus_claim_revision();
    }

    pub(super) fn child_claimed_focus(&self, window: &Window) -> bool {
        // NumberInput and other children can claim focus without preventing the mouse default.
        window.default_prevented() || window.focus_claim_revision() != self.pre_bubble_focus_rev
    }

    pub(super) fn prepare_pointer_down(
        &self,
        yield_to_child_focus: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if window.captured_pointer().is_some() {
            return false;
        }
        if yield_to_child_focus && self.child_claimed_focus(window) {
            window.prevent_default();
        } else {
            // A focusable child may claim focus on any button. Canvas-owned gestures take it
            // back before blur is delivered so embedded inputs cannot cancel a pan or drag.
            self.handle.focus(window, cx);
        }
        true
    }
}
