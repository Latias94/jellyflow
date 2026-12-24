//! Motion policies and analytic responses driven by host time.
use crate::{LayoutMotionCurve, PanInertia, ViewportTransition};
use serde::{Deserialize, Serialize};

/// Fraction of remaining distance covered in a first-order exponential step.
#[must_use]
pub fn exp_decay_factor(dt_secs: f32, tau_secs: f32) -> f32 {
    if !dt_secs.is_finite() || dt_secs <= 0.0 {
        return 0.0;
    }
    if !tau_secs.is_finite() || tau_secs <= 0.0 {
        return 1.0;
    }
    ((1.0 - (-f64::from(dt_secs) / f64::from(tau_secs)).exp()) as f32).clamp(0.0, 1.0)
}

/// Coordinated motion defaults for the canvas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MotionPreset {
    #[default]
    Snappy,
    Fluid,
    Instant,
}

/// Exponential time constants in seconds. A nonpositive value snaps to the target.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct OpticalMotionPolicy {
    pub hover_tau_secs: f32,
    pub emphasis_tau_secs: f32,
    pub drag_lift_tau_secs: f32,
    pub drop_preview_tau_secs: f32,
    pub max_active_channels: usize,
}

impl OpticalMotionPolicy {
    pub(crate) fn transition_factor(dt: f32, tau: f32, entering: bool) -> f32 {
        exp_decay_factor(dt, tau * if entering { 0.65 } else { 1.35 })
    }
}

impl Default for OpticalMotionPolicy {
    fn default() -> Self {
        Self {
            hover_tau_secs: 0.05,
            emphasis_tau_secs: 0.09,
            drag_lift_tau_secs: 0.06,
            drop_preview_tau_secs: 0.07,
            max_active_channels: 512,
        }
    }
}

/// Lifetime and shared node/edge budget for non-interactive exit snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ExitGhostPolicy {
    pub enabled: bool,
    pub duration_secs: f32,
    pub max_ghosts: usize,
    pub scale_target: f32,
}

impl Default for ExitGhostPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            duration_secs: 0.14,
            max_ghosts: 96,
            scale_target: 0.94,
        }
    }
}

/// Canvas motion defaults. Customize individual channels after selecting a preset.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MotionProfile {
    /// Strength of bounded direct-pan resistance. Zero keeps the hard clamp.
    pub overscroll_resistance: f32,
    pub preset: MotionPreset,
    pub camera: ViewportTransition,
    pub wheel_zoom_smoothing: Option<ViewportTransition>,
    pub pan_inertia: Option<PanInertia>,
    pub layout: LayoutMotionCurve,
    pub preview: LayoutMotionCurve,
    pub container_fold: LayoutMotionCurve,
    pub drop_settle: Option<LayoutMotionCurve>,
    pub optical: OpticalMotionPolicy,
    pub exit_ghost: ExitGhostPolicy,
}

fn spring(response_secs: f32, damping_ratio: f32) -> LayoutMotionCurve {
    LayoutMotionCurve::Spring {
        response_secs,
        damping_ratio,
    }
}

impl Default for MotionProfile {
    fn default() -> Self {
        Self::snappy()
    }
}

impl MotionProfile {
    #[must_use]
    pub fn with_overscroll_resistance(mut self, resistance: f32) -> Self {
        self.overscroll_resistance = if resistance.is_finite() {
            resistance.clamp(0., 0.95)
        } else {
            0.
        };
        self
    }

    #[must_use]
    pub fn snappy() -> Self {
        Self {
            overscroll_resistance: 0.,
            preset: MotionPreset::Snappy,
            camera: ViewportTransition::spring(0.16, 1.0),
            wheel_zoom_smoothing: Some(ViewportTransition::spring(0.08, 1.0)),
            pan_inertia: Some(PanInertia::crisp()),
            layout: spring(0.18, 1.0),
            preview: spring(0.14, 1.0),
            container_fold: spring(0.18, 1.0),
            drop_settle: Some(spring(0.12, 1.0)),
            optical: OpticalMotionPolicy::default(),
            exit_ghost: ExitGhostPolicy::default(),
        }
    }

    #[must_use]
    pub fn fluid() -> Self {
        Self {
            preset: MotionPreset::Fluid,
            camera: ViewportTransition::spring(0.24, 0.94),
            wheel_zoom_smoothing: Some(ViewportTransition::spring(0.11, 1.0)),
            layout: spring(0.24, 0.94),
            preview: spring(0.18, 0.96),
            container_fold: spring(0.22, 1.0),
            drop_settle: Some(spring(0.14, 1.0)),
            optical: OpticalMotionPolicy {
                hover_tau_secs: 0.07,
                emphasis_tau_secs: 0.12,
                drag_lift_tau_secs: 0.08,
                drop_preview_tau_secs: 0.09,
                ..Default::default()
            },
            exit_ghost: ExitGhostPolicy {
                duration_secs: 0.18,
                ..Default::default()
            },
            ..Self::snappy()
        }
    }

    #[must_use]
    pub fn instant() -> Self {
        Self {
            overscroll_resistance: 0.,
            preset: MotionPreset::Instant,
            camera: ViewportTransition::instant(),
            wheel_zoom_smoothing: None,
            pan_inertia: None,
            layout: spring(0.0, 1.0),
            preview: spring(0.0, 1.0),
            container_fold: spring(0.0, 1.0),
            drop_settle: None,
            optical: OpticalMotionPolicy {
                hover_tau_secs: 0.0,
                emphasis_tau_secs: 0.0,
                drag_lift_tau_secs: 0.0,
                drop_preview_tau_secs: 0.0,
                max_active_channels: 0,
            },
            exit_ghost: ExitGhostPolicy {
                enabled: false,
                duration_secs: 0.0,
                max_ghosts: 0,
                scale_target: 1.0,
            },
        }
    }

    #[must_use]
    pub fn for_preset(preset: MotionPreset) -> Self {
        match preset {
            MotionPreset::Snappy => Self::snappy(),
            MotionPreset::Fluid => Self::fluid(),
            MotionPreset::Instant => Self::instant(),
        }
    }

    /// Whether all configured channels are disabled, regardless of preset.
    #[must_use]
    pub fn is_instant(&self) -> bool {
        let positive = |x: f32| x.is_finite() && x > 0.0;
        let instant = |v: ViewportTransition| match v.curve {
            crate::CameraCurve::EaseOutCubic => !positive(v.duration_secs),
            crate::CameraCurve::Spring {
                response_secs,
                damping_ratio,
            } => !positive(response_secs) || !positive(damping_ratio),
        };
        let o = self.optical;
        instant(self.camera)
            && self.wheel_zoom_smoothing.is_none_or(instant)
            && self.pan_inertia.is_none_or(|pan| {
                !positive(pan.decay_rate)
                    || !positive(pan.stop_speed_px_per_sec)
                    || !positive(pan.max_speed_px_per_sec)
                    || !pan.launch_speed_px_per_sec.is_finite()
                    || pan.launch_speed_px_per_sec < 0.0
                    || pan.max_speed_px_per_sec
                        < pan.launch_speed_px_per_sec.max(pan.stop_speed_px_per_sec)
            })
            && self.layout.is_instant()
            && self.preview.is_instant()
            && self.container_fold.is_instant()
            && self.drop_settle.is_none_or(LayoutMotionCurve::is_instant)
            && (o.max_active_channels == 0
                || ![
                    o.hover_tau_secs,
                    o.emphasis_tau_secs,
                    o.drag_lift_tau_secs,
                    o.drop_preview_tau_secs,
                ]
                .into_iter()
                .any(positive))
            && (!self.exit_ghost.enabled
                || self.exit_ghost.max_ghosts == 0
                || !positive(self.exit_ghost.duration_secs))
    }

    #[must_use]
    pub fn effective(self, reduce_motion: bool) -> Self {
        if reduce_motion { Self::instant() } else { self }
    }
}

/// Only the latest scheduled generation may settle the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ViewportSettleWake {
    pub document: Option<crate::DocumentKey>,
    pub generation: u64,
    pub delay_secs: f32,
}

impl ViewportSettleWake {
    #[must_use]
    pub const fn new(
        document: Option<crate::DocumentKey>,
        generation: u64,
        delay_secs: f32,
    ) -> Self {
        Self {
            document,
            generation,
            delay_secs,
        }
    }
}

// Maps initial position error and velocity to their values at elapsed time t.
// Evaluating from the original endpoints avoids accumulated f32 rounding at high zoom.
pub(crate) struct DampedSpringResponse {
    position: f64,
    momentum: f64,
    d_position: f64,
    d_momentum: f64,
}

impl DampedSpringResponse {
    pub(crate) fn cubic(t: f64, duration: f64, retarget: bool) -> Self {
        let u = t / duration;
        let r = 1.0 - u;
        if retarget {
            // Cubic Hermite with the incoming slope and zero terminal slope.
            Self {
                position: r * r * (1.0 + 2.0 * u),
                momentum: t * r * r,
                d_position: -6.0 * u * r / duration,
                d_momentum: r * (1.0 - 3.0 * u),
            }
        } else {
            Self {
                position: r.powi(3),
                momentum: 0.0,
                d_position: -3.0 * r * r / duration,
                d_momentum: 0.0,
            }
        }
    }

    pub(crate) fn spring(t: f64, omega: f64, damping: f64) -> Self {
        // Exact solution of x'' + 2*a*x' + omega²*x = 0, including over-damping
        // without multiplying a growing hyperbolic function by a vanishing exponential.
        let a = omega * damping;
        let b = omega * (1.0 - damping * damping).abs().sqrt();
        let (c, s) = if damping > 1.0 {
            let slow = (-omega * omega * t / (a + b)).exp();
            let fast = (-(a + b) * t).exp();
            ((slow + fast) * 0.5, (slow - fast) / (2.0 * b))
        } else {
            let decay = (-a * t).exp();
            if damping == 1.0 {
                (decay, t * decay)
            } else {
                (decay * (b * t).cos(), decay * (b * t).sin() / b)
            }
        };
        Self {
            position: c + a * s,
            momentum: s,
            d_position: -omega * omega * s,
            d_momentum: c - a * s,
        }
    }

    pub(crate) fn sample(&self, error: f64, velocity: f64) -> (f64, f64) {
        (
            self.position * error + self.momentum * velocity,
            self.d_position * error + self.d_momentum * velocity,
        )
    }
}
