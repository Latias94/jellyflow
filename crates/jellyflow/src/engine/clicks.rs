use crate::{HitTarget, PointerSample};

const DOUBLE_CLICK_SECS: f64 = 0.5;

#[derive(Debug, Clone, Copy)]
struct Click {
    target: HitTarget,
    sample: PointerSample,
}

impl Click {
    fn matches(self, other: Self, threshold: f32) -> bool {
        self.target == other.target
            && self.sample.button == other.sample.button
            && self.sample.modifiers == other.sample.modifiers
            && self.sample.view_pos.distance_to(other.sample.view_pos) < threshold
    }
}

#[derive(Debug, Clone, Copy)]
struct Press {
    click: Click,
    double: bool,
    threshold: f32,
}

#[derive(Debug, Default, Clone)]
pub(super) struct ClickTracker {
    completed: Option<Click>,
    pressed: Option<Press>,
}

impl ClickTracker {
    pub(super) fn begin(&mut self, target: HitTarget, sample: PointerSample, threshold: f32) {
        let threshold = if threshold.is_finite() && threshold > 0.0 {
            threshold
        } else {
            4.0
        };
        let click = Click { target, sample };
        let double = self.completed.take().is_some_and(|last| {
            let elapsed = sample.timestamp_secs - last.sample.timestamp_secs;
            last.matches(click, threshold)
                && ((0.0..=DOUBLE_CLICK_SECS).contains(&elapsed)
                    || (!elapsed.is_finite() && sample.click_count == 2))
        });
        self.pressed = Some(Press {
            click,
            double,
            threshold,
        });
    }

    pub(super) fn moved(&mut self, sample: PointerSample) {
        if self.pressed.is_some_and(|press| {
            press.click.sample.view_pos.distance_to(sample.view_pos) >= press.threshold
        }) {
            self.pressed = None;
        }
    }

    pub(super) fn is_pressed(&self) -> bool {
        self.pressed.is_some()
    }

    /// Returns the completed target and whether this release confirms a double click.
    pub(super) fn release(
        &mut self,
        target: HitTarget,
        sample: PointerSample,
    ) -> Option<(HitTarget, bool)> {
        let press = self.pressed.take()?;
        let click = Click { target, sample };
        if !press.click.matches(click, press.threshold) {
            return None;
        }
        self.completed = (!press.double).then_some(click);
        Some((target, press.double))
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}
