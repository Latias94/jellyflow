use crate::{CanvasPart, HitTarget, PointerSample};

#[derive(Debug, Clone, Copy)]
struct Click {
    target: HitTarget,
    part: CanvasPart,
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
    double: Option<(HitTarget, CanvasPart)>,
    threshold: f32,
}

#[derive(Debug, Default, Clone)]
pub(super) struct ClickTracker {
    completed: Option<Click>,
    pressed: Option<Press>,
}

impl ClickTracker {
    pub(super) fn begin(
        &mut self,
        target: HitTarget,
        part: CanvasPart,
        sample: PointerSample,
        threshold: f32,
        gestures: &crate::GestureSettings,
    ) {
        let threshold = if threshold.is_finite() && threshold > 0.0 {
            threshold
        } else {
            4.0
        };
        let click = Click {
            target,
            part,
            sample,
        };
        let double = self.completed.take().and_then(|last| {
            let mut second = click;
            let edge_to_bend =
                matches!((last.target, click.target), (HitTarget::Edge(a), HitTarget::Bend(b)) if a == b);
            if edge_to_bend {
                second.target = last.target;
            }
            let same_specific_part = {
                let specific = |p: CanvasPart| {
                    matches!(p, CanvasPart::Host(_) | CanvasPart::EdgeLabel { .. }).then_some(p)
                };
                specific(last.part) == specific(click.part)
            };
            let elapsed = sample.timestamp_secs - last.sample.timestamp_secs;
            (last.matches(second, gestures.double_click_slop_px)
                && (edge_to_bend || same_specific_part)
                && ((0.0..=gestures.double_click_timeout_secs).contains(&elapsed)
                    || (!elapsed.is_finite() && sample.click_count == 2)))
            .then_some((last.target, last.part))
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

    /// Returns the completed target, originating part, and whether this release confirms a double click.
    pub(super) fn release(
        &mut self,
        target: HitTarget,
        part: CanvasPart,
        sample: PointerSample,
    ) -> Option<(HitTarget, CanvasPart, bool)> {
        let press = self.pressed.take()?;
        let click = Click {
            target,
            part,
            sample: PointerSample {
                modifiers: press.click.sample.modifiers,
                ..sample
            },
        };
        if !press.click.matches(click, press.threshold) {
            return None;
        }
        self.completed = press.double.is_none().then_some(press.click);
        let (resolved_target, resolved_part) = press.double.unwrap_or((target, part));
        Some((resolved_target, resolved_part, press.double.is_some()))
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}
