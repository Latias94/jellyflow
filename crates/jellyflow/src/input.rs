//! Renderer-neutral input samples, bindings, and dispatch effects.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{
    ApplyOutcome, CanvasEvent, CanvasKeyAction, CanvasPoint, CursorHint, HitTarget, OverlayId,
    SelectionMode, ViewDelta, ViewPoint, ViewRect, ViewSize,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PointerButton {
    Left,
    Middle,
    Right,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[non_exhaustive]
pub struct ModifiersState {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
    pub meta: bool,
    /// Platform command modifier (Cmd on macOS, Ctrl elsewhere).
    pub secondary: bool,
}

impl ModifiersState {
    pub const NONE: Self = Self::new(false, false, false, false, false);
    pub const SHIFT: Self = Self::new(true, false, false, false, false);
    pub const ALT: Self = Self::new(false, true, false, false, false);
    pub const CONTROL: Self = Self::new(false, false, true, false, false);
    pub const META: Self = Self::new(false, false, false, true, false);
    pub const SECONDARY: Self = Self::new(false, false, false, false, true);

    #[must_use]
    pub const fn new(shift: bool, alt: bool, control: bool, meta: bool, secondary: bool) -> Self {
        Self {
            shift,
            alt,
            control,
            meta,
            secondary,
        }
    }

    #[must_use]
    pub const fn with_shift(mut self, shift: bool) -> Self {
        self.shift = shift;
        self
    }

    #[must_use]
    pub const fn with_alt(mut self, alt: bool) -> Self {
        self.alt = alt;
        self
    }

    #[must_use]
    pub const fn with_control(mut self, control: bool) -> Self {
        self.control = control;
        self
    }

    #[must_use]
    pub const fn with_meta(mut self, meta: bool) -> Self {
        self.meta = meta;
        self
    }

    #[must_use]
    pub const fn with_secondary(mut self, secondary: bool) -> Self {
        self.secondary = secondary;
        self
    }

    #[must_use]
    pub const fn any(self) -> bool {
        self.shift || self.alt || self.control || self.meta || self.secondary
    }

    #[must_use]
    pub const fn only_secondary(self) -> bool {
        self.secondary && !self.shift && !self.alt && !(self.control && self.meta)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct PointerSample {
    pub pressure: Option<f32>,
    pub view_pos: ViewPoint,
    /// The event button, or the held button for motion (Left for unbuttoned hover).
    pub button: PointerButton,
    pub modifiers: ModifiersState,
    pub viewport_size: ViewSize,
    /// Host-supplied monotonic time, in seconds.
    pub timestamp_secs: f64,
    /// Native click count, if reported; never substitutes for a completed core click.
    pub click_count: u8,
}

impl PointerSample {
    #[must_use]
    pub const fn new(
        view_pos: ViewPoint,
        button: PointerButton,
        modifiers: ModifiersState,
        viewport_size: ViewSize,
        timestamp_secs: f64,
        click_count: u8,
    ) -> Self {
        Self {
            view_pos,
            button,
            modifiers,
            viewport_size,
            timestamp_secs,
            click_count,
            pressure: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WheelSource {
    #[default]
    Unknown,
    MouseWheel,
    Precision,
    Touch,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GesturePhase {
    /// A standalone sample with per-event ownership.
    #[default]
    None,
    Start,
    Update,
    Momentum,
    End,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct WheelSample {
    pub view_pos: ViewPoint,
    pub delta_px: ViewDelta,
    pub source: WheelSource,
    pub phase: GesturePhase,
    pub modifiers: ModifiersState,
    pub viewport_size: ViewSize,
    /// Set when the host has already smoothed the zoom sample.
    pub pre_smoothed: bool,
}

impl WheelSample {
    #[must_use]
    pub const fn new(
        view_pos: ViewPoint,
        delta_px: ViewDelta,
        modifiers: ModifiersState,
        viewport_size: ViewSize,
    ) -> Self {
        Self {
            view_pos,
            delta_px,
            modifiers,
            viewport_size,
            source: WheelSource::Unknown,
            pre_smoothed: false,
            phase: GesturePhase::None,
        }
    }

    #[must_use]
    pub const fn with_pre_smoothed(mut self, pre_smoothed: bool) -> Self {
        self.pre_smoothed = pre_smoothed;
        self
    }

    #[must_use]
    pub const fn with_source(mut self, source: WheelSource) -> Self {
        self.source = source;
        self
    }

    #[must_use]
    pub const fn with_phase(mut self, phase: GesturePhase) -> Self {
        self.phase = phase;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct PinchSample {
    pub view_pos: ViewPoint,
    pub scale_factor: f32,
    /// View pixels to translate after scaling around `view_pos`.
    pub pan_delta: ViewDelta,
    pub phase: GesturePhase,
    pub viewport_size: ViewSize,
}

impl PinchSample {
    #[must_use]
    pub const fn new(view_pos: ViewPoint, scale_factor: f32, viewport_size: ViewSize) -> Self {
        Self {
            view_pos,
            scale_factor,
            viewport_size,
            pan_delta: ViewDelta::new(0., 0.),
            phase: GesturePhase::None,
        }
    }

    #[must_use]
    pub const fn with_pan_delta(mut self, delta: ViewDelta) -> Self {
        self.pan_delta = delta;
        self
    }

    #[must_use]
    pub const fn with_phase(mut self, phase: GesturePhase) -> Self {
        self.phase = phase;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ExternalDragInput {
    Enter {
        payload_id: String,
        sample: PointerSample,
    },
    Move(PointerSample),
    Drop(PointerSample),
    /// Clear the canvas preview while the host keeps the drag resumable.
    Leave,
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum CanvasInput {
    PointerDown(PointerSample),
    PointerMove(PointerSample),
    PointerUp(PointerSample),
    PointerCancel,
    PointerLeave,
    Key(KeySample),
    /// A semantic command already resolved by the host, subject to canvas focus and edit ownership.
    KeyBinding(KeyBinding),
    /// Keyboard modifiers changed without pointer movement (refreshes active gestures in place).
    ModifiersChanged(ModifiersState),
    Wheel(WheelSample),
    Pinch(PinchSample),
    ExternalDrag(ExternalDragInput),
    FocusLost,
    WindowBlur,
    Tick {
        dt_secs: f32,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AxisInputPolicy {
    #[default]
    AllowCanvas,
    BlockCanvas,
}

/// Native hit and focus facts that a renderer-neutral engine cannot infer.
/// An interactive widget owns input by default. The allow builders opt individual
/// gestures back into the canvas even over a widget.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct InputContext {
    pub has_keyboard_focus: bool,
    pub over_interactive_child: bool,
    pub over_selectable_text: bool,
    pub has_text_selection: bool,
    pub over_overlay: Option<OverlayId>,
    pub minimap_rect: Option<ViewRect>,
    pub over_interactive_widget: bool,
    pub over_occluder: bool,
    pub allow_wheel: bool,
    pub allow_pinch: bool,
    pub allow_drag: bool,
    wheel_override: bool,
    pinch_override: bool,
    drag_override: bool,
}

impl Default for InputContext {
    fn default() -> Self {
        Self {
            has_keyboard_focus: false,
            over_interactive_child: false,
            over_selectable_text: false,
            has_text_selection: false,
            over_overlay: None,
            minimap_rect: None,
            over_interactive_widget: false,
            over_occluder: false,
            allow_wheel: true,
            allow_pinch: true,
            allow_drag: true,
            wheel_override: false,
            pinch_override: false,
            drag_override: false,
        }
    }
}

impl InputContext {
    #[must_use]
    pub const fn with_allow_wheel(mut self, allow: bool) -> Self {
        self.allow_wheel = allow;
        self.wheel_override = true;
        self
    }

    #[must_use]
    pub const fn with_allow_pinch(mut self, allow: bool) -> Self {
        self.allow_pinch = allow;
        self.pinch_override = true;
        self
    }

    #[must_use]
    pub const fn with_allow_drag(mut self, allow: bool) -> Self {
        self.allow_drag = allow;
        self.drag_override = true;
        self
    }

    #[must_use]
    pub const fn with_over_occluder(mut self, over: bool) -> Self {
        self.over_occluder = over;
        self
    }

    pub(crate) fn accepts_wheel(self) -> bool {
        self.allow_wheel && (!self.over_interactive_widget || self.wheel_override)
    }

    pub(crate) fn accepts_pinch(self) -> bool {
        self.allow_pinch && (!self.over_interactive_widget || self.pinch_override)
    }

    pub(crate) fn child_owns_press(self) -> bool {
        (self.over_interactive_child || self.over_interactive_widget) && !self.drag_override
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum LogicalKey {
    Escape,
    Delete,
    Backspace,
    Tab,
    Enter,
    F2,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Space,
    Char(char),
    Plus,
    Minus,
    Zero,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeySample {
    pub key: LogicalKey,
    pub modifiers: ModifiersState,
    pub pressed: bool,
    pub composing: bool,
    pub repeat: bool,
}

impl KeySample {
    #[must_use]
    pub const fn new(key: LogicalKey, modifiers: ModifiersState) -> Self {
        Self {
            key,
            modifiers,
            pressed: true,
            composing: false,
            repeat: false,
        }
    }

    #[must_use]
    pub const fn with_composing(mut self, composing: bool) -> Self {
        self.composing = composing;
        self
    }
    #[must_use]
    pub const fn with_repeat(mut self, repeat: bool) -> Self {
        self.repeat = repeat;
        self
    }
    #[must_use]
    pub const fn with_pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum HostShortcut {
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    Duplicate,
    SelectAll,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    FitView,
}

/// Who handles Undo, Redo, Copy, Cut, Paste and Duplicate shortcuts when the canvas owns the input.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[non_exhaustive]
pub enum HostShortcutPolicy {
    #[default]
    HandleInEngine,
    EmitEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum KeyBinding {
    Action(CanvasKeyAction),
    Shortcut(HostShortcut),
    SpacePan(bool),
}

impl KeyBinding {
    fn accepts_repeat(self) -> bool {
        !matches!(
            self,
            Self::Shortcut(
                HostShortcut::Paste
                    | HostShortcut::Duplicate
                    | HostShortcut::Copy
                    | HostShortcut::Cut
            ) | Self::Action(CanvasKeyAction::EditSelection | CanvasKeyAction::ToggleCollapse)
        )
    }
}

/// A logical key and its exact modifier state. Shift remains explicit even for letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    pub key: LogicalKey,
    pub modifiers: ModifiersState,
}

impl KeyChord {
    #[must_use]
    pub const fn new(key: LogicalKey, modifiers: ModifiersState) -> Self {
        let key = match key {
            LogicalKey::Char(c) => LogicalKey::Char(c.to_ascii_lowercase()),
            other => other,
        };
        Self { key, modifiers }
    }

    /// Creates a chord with no active modifiers.
    #[must_use]
    pub const fn bare(key: LogicalKey) -> Self {
        Self::new(key, ModifiersState::NONE)
    }

    /// Creates a cross-platform command chord (`Ctrl` on Windows/Linux, `Cmd` on macOS).
    #[must_use]
    pub const fn secondary(key: LogicalKey) -> Self {
        Self::new(key, ModifiersState::SECONDARY)
    }

    fn normalized(self) -> Self {
        Self::new(self.key, self.modifiers)
    }
}

/// A per-event answer or a persistent override for a single chord.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum KeyBindingOverride {
    /// Consult the next layer of bindings.
    #[default]
    Inherit,
    /// Leave the event available to the host without consulting lower layers.
    Unbound,
    Bind(KeyBinding),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum KeymapMode {
    /// Fall back to the profile's input bindings.
    #[default]
    Default,
    /// Only explicit bindings are active.
    HostOnly,
}

/// Pane-local shortcuts. The empty map needs no heap storage.
/// Overrides serialize as ordered records so JSON and TOML never need compound map keys.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeymapOverrides {
    mode: KeymapMode,
    #[serde(with = "keymap_entries")]
    overrides: BTreeMap<KeyChord, KeyBindingOverride>,
}

mod keymap_entries {
    use super::{BTreeMap, KeyBindingOverride, KeyChord};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Entry {
        chord: KeyChord,
        binding: KeyBindingOverride,
    }

    pub(super) fn serialize<S: Serializer>(
        entries: &BTreeMap<KeyChord, KeyBindingOverride>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            entries
                .iter()
                .map(|(&chord, &binding)| Entry { chord, binding }),
        )
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<KeyChord, KeyBindingOverride>, D::Error> {
        Ok(Vec::<Entry>::deserialize(deserializer)?
            .into_iter()
            .map(|entry| (entry.chord.normalized(), entry.binding))
            .collect())
    }
}

impl KeymapOverrides {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn host_only() -> Self {
        Self::new().with_mode(KeymapMode::HostOnly)
    }

    #[must_use]
    pub fn with_mode(mut self, mode: KeymapMode) -> Self {
        self.mode = mode;
        self
    }

    #[must_use]
    pub fn with_bind(mut self, chord: KeyChord, binding: KeyBinding) -> Self {
        self.bind(chord, binding);
        self
    }

    #[must_use]
    pub fn with_unbind(mut self, chord: KeyChord) -> Self {
        self.unbind(chord);
        self
    }

    pub fn bind(&mut self, chord: KeyChord, binding: KeyBinding) {
        self.overrides
            .insert(chord.normalized(), KeyBindingOverride::Bind(binding));
    }

    pub fn unbind(&mut self, chord: KeyChord) {
        self.overrides
            .insert(chord.normalized(), KeyBindingOverride::Unbound);
    }

    /// Restores the mode's fallback for this chord.
    pub fn clear(&mut self, chord: KeyChord) {
        self.overrides.remove(&chord.normalized());
    }

    /// Removes all overrides, preserving the current mode.
    pub fn clear_all(&mut self) {
        self.overrides.clear();
    }

    #[must_use]
    pub fn mode(&self) -> KeymapMode {
        self.mode
    }

    #[must_use]
    pub fn entries(&self) -> &BTreeMap<KeyChord, KeyBindingOverride> {
        &self.overrides
    }

    /// Looks up an explicit override for `chord`.
    ///
    /// Checks the exact normalized chord first. When absent and `chord.modifiers` has
    /// `secondary` set without both `control` and `meta` pressed together, falls back to the
    /// portable secondary-only chord (`control = false, meta = false, secondary = true`,
    /// preserving `shift` and `alt`).
    #[must_use]
    pub fn lookup(&self, chord: KeyChord) -> Option<KeyBindingOverride> {
        let exact = chord.normalized();
        if let Some(&entry) = self.overrides.get(&exact) {
            return Some(entry);
        }
        let m = exact.modifiers;
        if m.secondary && !(m.control && m.meta) && (m.control || m.meta) {
            let portable = KeyChord::new(
                exact.key,
                ModifiersState::new(m.shift, m.alt, false, false, true),
            );
            return self.overrides.get(&portable).copied();
        }
        None
    }

    #[must_use]
    pub fn resolve(&self, base: InputBindings, sample: KeySample) -> Option<KeyBinding> {
        self.resolve_with(base, sample, KeyBindingOverride::Inherit)
    }

    /// Resolves a key sample by combining a host [`KeyBindingOverride`] decision with this
    /// pane's [`KeymapOverrides`] and base [`InputBindings`].
    ///
    /// Composition events (`sample.composing`) always resolve to `None`. When `decision` is
    /// [`KeyBindingOverride::Inherit`], pane-local overrides are consulted (exact chord first,
    /// then portable `secondary` fallback when applicable) before falling back to `base` under
    /// [`KeymapMode::Default`]. Explicit bindings emit key-up releases for
    /// [`KeyBinding::SpacePan`] and ignore auto-repeated presses for non-repeatable bindings.
    #[must_use]
    pub fn resolve_with(
        &self,
        base: InputBindings,
        sample: KeySample,
        mut decision: KeyBindingOverride,
    ) -> Option<KeyBinding> {
        if sample.composing {
            return None;
        }
        if decision == KeyBindingOverride::Inherit && !self.overrides.is_empty() {
            decision = self
                .lookup(KeyChord::new(sample.key, sample.modifiers))
                .unwrap_or_default();
        }
        match decision {
            KeyBindingOverride::Inherit if self.mode == KeymapMode::Default => base.resolve(sample),
            KeyBindingOverride::Inherit | KeyBindingOverride::Unbound => None,
            KeyBindingOverride::Bind(KeyBinding::SpacePan(_)) if !sample.pressed => {
                Some(KeyBinding::SpacePan(false))
            }
            KeyBindingOverride::Bind(binding) => {
                (sample.pressed && (!sample.repeat || binding.accepts_repeat())).then_some(binding)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum InputPreset {
    /// Device-aware defaults: discrete mouse wheels zoom, precision trackpads/touch pan,
    /// and unknown sources default to pan.
    Auto,
    #[default]
    Mouse,
    Trackpad,
    Dify,
    Blueprint,
}

/// Concrete canvas action executed for a plain scroll-wheel gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum WheelAction {
    Zoom,
    Pan,
}

/// Controls how plain scroll-wheel gestures map to canvas zoom vs. pan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum WheelMode {
    /// Always zoom on plain scroll (`Shift` pans), regardless of [`WheelSource`].
    Zoom,
    /// Always pan on plain scroll (`Ctrl`/`Cmd` zooms), regardless of [`WheelSource`].
    Pan,
    /// Route by physical [`WheelSource`] (`MouseWheel` zooms, `Precision`/`Touch` pans),
    /// falling back to `unknown` only when the platform reports [`WheelSource::Unknown`].
    Auto { unknown: WheelAction },
}

impl Default for WheelMode {
    fn default() -> Self {
        Self::AUTO
    }
}

impl WheelMode {
    /// Device-aware scroll routing whose `WheelSource::Unknown` fallback is pan.
    pub const AUTO: Self = Self::Auto {
        unknown: WheelAction::Pan,
    };

    /// Device-aware scroll routing whose `WheelSource::Unknown` fallback is zoom.
    #[must_use]
    pub const fn auto_prefer_zoom() -> Self {
        Self::Auto {
            unknown: WheelAction::Zoom,
        }
    }

    /// Device-aware scroll routing whose `WheelSource::Unknown` fallback is pan.
    #[must_use]
    pub const fn auto_prefer_pan() -> Self {
        Self::AUTO
    }

    /// Resolves the effective scroll action for a physical [`WheelSource`].
    #[must_use]
    pub const fn resolve(self, source: WheelSource) -> WheelAction {
        match self {
            Self::Zoom => WheelAction::Zoom,
            Self::Pan => WheelAction::Pan,
            Self::Auto { unknown } => match source {
                WheelSource::Unknown => unknown,
                WheelSource::MouseWheel => WheelAction::Zoom,
                WheelSource::Precision | WheelSource::Touch => WheelAction::Pan,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum PanButtons {
    None,
    Middle,
    Right,
    MiddleOrRight,
}

impl PanButtons {
    #[must_use]
    pub const fn contains(self, button: PointerButton) -> bool {
        matches!(
            (self, button),
            (Self::Middle | Self::MiddleOrRight, PointerButton::Middle)
                | (Self::Right | Self::MiddleOrRight, PointerButton::Right)
        )
    }
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ArrowKeyMode {
    #[default]
    BranchOrSpatial,
    SpatialOnly,
    NudgeSelection,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TabNavigationPolicy {
    #[default]
    CycleNodes,
    ExitAtBoundary,
    Host,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EditEndReason {
    Host,
    Committed,
    Cancelled,
    FocusLost,
    ClickedOutside,
    FocusRootChanged,
    DocumentChanged,
    ViewRestored,
    TargetHidden,
}

/// Native focus ownership is known to the host editor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EndEditFocusPolicy {
    Preserve,
    #[default]
    RestoreIfOwned,
    RequestCanvas,
}

/// Maps physical inputs to canvas actions, independently from gesture behavior.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct InputBindings {
    pub host_shortcut_policy: HostShortcutPolicy,
    pub pan_button: PanButtons,
    pub wheel_mode: WheelMode,
    pub space_left_pan: bool,
    pub right_ctrl_cut: bool,
    pub branch_shortcuts: bool,
    pub context_menu: bool,
    pub wheel_zoom_sensitivity: f32,
    #[serde(default)]
    pub tab_navigation: TabNavigationPolicy,
    pub arrow_key_mode: ArrowKeyMode,
    pub auto_reveal_keyboard_selection: bool,
}

impl Default for InputBindings {
    fn default() -> Self {
        Self::for_preset(InputPreset::Mouse)
    }
}

impl InputBindings {
    #[must_use]
    pub const fn with_tab_navigation(mut self, policy: TabNavigationPolicy) -> Self {
        self.tab_navigation = policy;
        self
    }

    #[must_use]
    pub const fn for_preset(preset: InputPreset) -> Self {
        Self {
            host_shortcut_policy: HostShortcutPolicy::HandleInEngine,
            pan_button: match preset {
                InputPreset::Auto | InputPreset::Mouse | InputPreset::Dify => PanButtons::Middle,
                InputPreset::Trackpad => PanButtons::None,
                InputPreset::Blueprint => PanButtons::MiddleOrRight,
            },
            wheel_mode: match preset {
                InputPreset::Auto => WheelMode::AUTO,
                InputPreset::Mouse | InputPreset::Blueprint => WheelMode::Zoom,
                InputPreset::Trackpad | InputPreset::Dify => WheelMode::Pan,
            },
            space_left_pan: true,
            right_ctrl_cut: !matches!(preset, InputPreset::Auto | InputPreset::Dify),
            branch_shortcuts: !matches!(preset, InputPreset::Blueprint),
            context_menu: false,
            wheel_zoom_sensitivity: 0.005,
            tab_navigation: TabNavigationPolicy::CycleNodes,
            arrow_key_mode: if matches!(preset, InputPreset::Blueprint) {
                ArrowKeyMode::SpatialOnly
            } else {
                ArrowKeyMode::BranchOrSpatial
            },
            auto_reveal_keyboard_selection: true,
        }
    }

    #[must_use]
    pub const fn selection_mode(self, modifiers: ModifiersState) -> SelectionMode {
        if modifiers.secondary {
            SelectionMode::Toggle
        } else if modifiers.shift {
            SelectionMode::Add
        } else {
            SelectionMode::Replace
        }
    }

    /// Resolves a logical key after the host has translated its native event.
    #[must_use]
    pub fn resolve(self, sample: KeySample) -> Option<KeyBinding> {
        self.resolve_builtin(sample)
            .filter(|binding| !sample.repeat || binding.accepts_repeat())
    }

    fn resolve_builtin(self, sample: KeySample) -> Option<KeyBinding> {
        use CanvasKeyAction as Action;
        use HostShortcut as Shortcut;
        use LogicalKey as Key;

        if sample.composing {
            return None;
        }
        let KeyChord { key, modifiers } = KeyChord::new(sample.key, sample.modifiers);
        if key == Key::Space && self.space_left_pan && (!sample.pressed || !modifiers.any()) {
            return Some(KeyBinding::SpacePan(sample.pressed));
        }
        if !sample.pressed {
            return None;
        }
        if key == Key::Escape {
            return Some(KeyBinding::Action(Action::Escape));
        }
        if modifiers.secondary && !modifiers.alt && !(modifiers.control && modifiers.meta) {
            let shortcut = match (key, modifiers.shift) {
                (Key::Char('z'), true) | (Key::Char('y'), false) => Shortcut::Redo,
                (Key::Char('z'), false) => Shortcut::Undo,
                (Key::Char('c'), false) => Shortcut::Copy,
                (Key::Char('x'), false) => Shortcut::Cut,
                (Key::Char('v'), false) => Shortcut::Paste,
                (Key::Char('d'), false) => Shortcut::Duplicate,
                (Key::Char('a'), false) => Shortcut::SelectAll,
                (Key::Plus | Key::Char('+' | '='), _) => Shortcut::ZoomIn,
                (Key::Minus | Key::Char('-'), false) => Shortcut::ZoomOut,
                (Key::Zero | Key::Char('0'), false) => Shortcut::ResetZoom,
                (Key::Zero | Key::Char('0'), true) => Shortcut::FitView,
                _ => return None,
            };
            return Some(KeyBinding::Shortcut(shortcut));
        }
        if modifiers.secondary || modifiers.control || modifiers.meta {
            return None;
        }
        if modifiers.alt {
            return match key {
                Key::ArrowUp if !modifiers.shift => {
                    Some(KeyBinding::Action(Action::NavigateUpstream))
                }
                Key::ArrowDown if !modifiers.shift => {
                    Some(KeyBinding::Action(Action::NavigateDownstream))
                }
                Key::ArrowLeft if !modifiers.shift => {
                    Some(KeyBinding::Action(Action::NavigateBack))
                }
                Key::ArrowRight if !modifiers.shift => {
                    Some(KeyBinding::Action(Action::NavigateForward))
                }
                _ => None,
            };
        }
        let action = match key {
            Key::Char(c @ ('[' | ']')) if !modifiers.shift => {
                Action::CycleLineagePeer { reverse: c == '[' }
            }
            Key::Delete | Key::Backspace if !modifiers.shift => Action::DeleteSelection,
            Key::F2 if !modifiers.shift => Action::EditSelection,
            Key::Tab if self.tab_navigation == TabNavigationPolicy::Host => return None,
            Key::Tab => Action::FocusNext {
                reverse: modifiers.shift,
            },
            Key::Char('f') if self.branch_shortcuts && !modifiers.shift => Action::ToggleCollapse,
            Key::Enter if self.branch_shortcuts && modifiers.shift => Action::ExitFocus,
            Key::Enter if self.branch_shortcuts => Action::FocusSubtree,
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown => {
                let (dx, dy, branch) = match key {
                    Key::ArrowLeft => (-1, 0, Action::NavigateParent),
                    Key::ArrowRight => (1, 0, Action::NavigateFirstChild),
                    Key::ArrowUp => (0, -1, Action::NavigatePrevSibling),
                    _ => (0, 1, Action::NavigateNextSibling),
                };
                match self.arrow_key_mode {
                    ArrowKeyMode::BranchOrSpatial if !modifiers.shift => branch,
                    ArrowKeyMode::SpatialOnly if !modifiers.shift => {
                        Action::NavigateSpatial { dx, dy }
                    }
                    _ => Action::Nudge {
                        dx,
                        dy,
                        fast: modifiers.shift,
                    },
                }
            }
            Key::Plus | Key::Char('+' | '=') => {
                return Some(KeyBinding::Shortcut(Shortcut::ZoomIn));
            }
            Key::Minus | Key::Char('-') => return Some(KeyBinding::Shortcut(Shortcut::ZoomOut)),
            Key::Zero | Key::Char('0') if modifiers.shift => {
                return Some(KeyBinding::Shortcut(Shortcut::FitView));
            }
            Key::Zero | Key::Char('0') => return Some(KeyBinding::Shortcut(Shortcut::ResetZoom)),
            _ => return None,
        };
        Some(KeyBinding::Action(action))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointerCaptureEffect {
    #[default]
    NoChange,
    Capture(PointerButton),
    Release,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FocusEffect {
    #[default]
    NoChange,
    RequestCanvas,
    CancelRequest,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ContextMenuRequest {
    pub document: Option<crate::DocumentKey>,
    pub revisions: Option<crate::GraphRevisions>,
    pub target: HitTarget,
    pub part: crate::CanvasPart,
    pub(crate) label_identity: Option<(u64, crate::EdgeLabelPlacement)>,
    pub canvas_pos: CanvasPoint,
    pub view_pos: ViewPoint,
}

impl ContextMenuRequest {
    /// Capture the document and label identity at the time the menu opens.
    #[must_use]
    pub fn new<S: crate::GraphSource + ?Sized>(
        source: &S,
        target: HitTarget,
        part: crate::CanvasPart,
        canvas_pos: CanvasPoint,
        view_pos: ViewPoint,
    ) -> Self {
        Self {
            document: Some(source.document_key()),
            revisions: source.revisions(),
            target,
            part,
            label_identity: Self::label_identity(source, part),
            canvas_pos,
            view_pos,
        }
    }

    /// Finds the existing node represented by the context menu target.
    #[must_use]
    pub fn owner_node<S: crate::GraphSource + ?Sized>(&self, source: &S) -> Option<crate::NodeId> {
        if !self.is_valid_for(source) {
            return None;
        }
        match self.part {
            crate::CanvasPart::SummaryBracket(node) => Some(node),
            _ => self.target.owner_node(source),
        }
    }

    // Slots are positional. Keep a compact identity for the label that occupied
    // the slot when this Copy request was issued. An absent primary can be valid.
    pub(crate) fn label_identity<S: crate::GraphSource + ?Sized>(
        source: &S,
        part: crate::CanvasPart,
    ) -> Option<(u64, crate::EdgeLabelPlacement)> {
        use std::hash::{Hash, Hasher};
        let crate::CanvasPart::EdgeLabel { edge, slot } = part else {
            return None;
        };
        let edge = source.edge(edge)?;
        let (text, placement) = edge.label_at(slot)?;
        let mut hash = std::hash::DefaultHasher::new();
        text.hash(&mut hash);
        Some((hash.finish(), placement))
    }

    /// Unrelated revisions are allowed while the original target still exists.
    #[must_use]
    pub fn is_valid_for<S: crate::GraphSource + ?Sized>(&self, source: &S) -> bool {
        self.document.is_none_or(|key| key == source.document_key())
            && self.target.exists_in(source)
            && match self.part {
                crate::CanvasPart::SummaryBracket(owner) => source
                    .node(owner)
                    .is_some_and(|n| n.branch_summary.is_some()),
                crate::CanvasPart::Port { node, port } => {
                    source.port(port).is_some_and(|p| p.node == node)
                }
                crate::CanvasPart::EdgeLabel { edge, slot } => {
                    self.target == HitTarget::Edge(edge)
                        && (slot == 0 || self.label_identity.is_some())
                        && Self::label_identity(source, self.part) == self.label_identity
                }
                _ => true,
            }
    }
}

/// Native effects, events, and the authoritative commit result for one input dispatch.
#[derive(Debug, Default, Clone, PartialEq)]
#[non_exhaustive]
pub struct CanvasEffects {
    pub wake: Option<crate::CanvasWake>,
    pub viewport_timer: crate::ViewportTimerAction,
    /// Suppress host external-drop fallback when the engine or handler consumed this drop.
    pub drop_handled: bool,
    pub capture: PointerCaptureEffect,
    pub cursor: Option<CursorHint>,
    pub focus: FocusEffect,
    pub events: Vec<CanvasEvent>,
    pub redraw: bool,
    pub needs_tick: bool,
    /// Includes physical motion, optical transitions and paint-only exit snapshots.
    pub needs_visual_frame: bool,
    pub consumed: bool,
    pub apply_outcomes: Vec<ApplyOutcome>,
    /// The canvas owns this primary press. Suppress native text selection for the press.
    pub suppress_text_selection: bool,
    pub clear_text_selection: bool,
}

/// Host clipboard contents at the pointer or the center of the current viewport.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PasteRequest {
    pub source_id: crate::GraphId,
    pub canvas_pos: CanvasPoint,
    pub view_pos: ViewPoint,
    pub text: Option<String>,
    pub has_image: bool,
    pub has_graph_clipboard: bool,
}

impl PasteRequest {
    #[must_use]
    pub fn new(
        source_id: crate::GraphId,
        canvas_pos: CanvasPoint,
        view_pos: ViewPoint,
        text: Option<String>,
        has_image: bool,
        has_graph_clipboard: bool,
    ) -> Self {
        Self {
            source_id,
            canvas_pos,
            view_pos,
            text,
            has_image,
            has_graph_clipboard,
        }
    }
}

impl CanvasEffects {
    pub fn clear(&mut self) {
        self.events.clear();
        self.apply_outcomes.clear();
        *self = Self {
            events: std::mem::take(&mut self.events),
            apply_outcomes: std::mem::take(&mut self.apply_outcomes),
            ..Default::default()
        }
    }
    pub fn last_apply_outcome(&self) -> Option<&ApplyOutcome> {
        self.apply_outcomes.last()
    }
    pub fn committed_receipts(&self) -> impl Iterator<Item = &crate::ChangeReceipt> {
        self.apply_outcomes.iter().filter_map(|o| {
            if let ApplyOutcome::Applied(r) = o {
                Some(r)
            } else {
                None
            }
        })
    }
    pub fn rejections(&self) -> impl Iterator<Item = &crate::CommitError> {
        self.apply_outcomes.iter().filter_map(|o| {
            if let ApplyOutcome::Rejected(e) = o {
                Some(e)
            } else {
                None
            }
        })
    }

    /// Append events in dispatch order. Later explicit host directives take precedence.
    pub fn merge(&mut self, other: Self) {
        self.redraw |= other.redraw || self.wake.is_some_and(|wake| wake.redraw);
        self.consumed |= other.consumed;
        self.drop_handled |= other.drop_handled;
        self.suppress_text_selection |= other.suppress_text_selection;
        self.clear_text_selection |= other.clear_text_selection;
        self.events.extend(other.events);
        self.cursor = other.cursor.or(self.cursor);
        // Reconcile wake and its mirror flags so they never contradict each other.
        if let Some(mut wake) = other.wake {
            self.redraw |= wake.redraw;
            wake.redraw = self.redraw;
            self.needs_tick = wake.needs_tick();
            self.needs_visual_frame = wake.needs_visual_frame();
            self.wake = Some(wake);
        } else {
            self.needs_tick |= other.needs_tick;
            self.needs_visual_frame |= other.needs_visual_frame;
            if other.needs_tick || other.needs_visual_frame {
                self.wake = None;
            } else if let Some(mut wake) = self.wake {
                wake.redraw = self.redraw;
                if (self.needs_tick && !wake.needs_tick())
                    || (self.needs_visual_frame && !wake.needs_visual_frame())
                {
                    self.wake = None;
                } else {
                    self.wake = Some(wake);
                }
            }
        }
        if other.viewport_timer != crate::ViewportTimerAction::NoChange {
            self.viewport_timer = other.viewport_timer;
        }
        if other.capture != PointerCaptureEffect::NoChange {
            self.capture = other.capture;
        }
        if other.focus != FocusEffect::NoChange {
            self.focus = other.focus;
        }
        self.apply_outcomes.extend(other.apply_outcomes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_wakes_preserves_redraw_in_both_orders() {
        let effects = |redraw| CanvasEffects {
            wake: Some(crate::CanvasWake {
                redraw,
                ..Default::default()
            }),
            ..Default::default()
        };
        for first in [false, true] {
            let mut merged = effects(first);
            merged.merge(effects(!first));
            assert!(merged.redraw && merged.wake.unwrap().redraw);
        }
    }

    #[test]
    fn tick_without_wake_keeps_earlier_redraw() {
        let mut effects = CanvasEffects {
            wake: Some(crate::CanvasWake {
                redraw: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        effects.merge(CanvasEffects {
            needs_tick: true,
            ..Default::default()
        });
        assert!(effects.redraw && effects.needs_tick && effects.wake.is_none());
    }

    #[test]
    fn modifiers_and_keymap_secondary_fallback_respects_precedence_and_platform_chords() {
        assert_eq!(ModifiersState::NONE, ModifiersState::default());
        assert_eq!(
            ModifiersState::SECONDARY
                .with_shift(true)
                .with_alt(true)
                .with_control(true)
                .with_meta(false),
            ModifiersState::new(true, true, true, false, true)
        );
        assert_eq!(
            KeyChord::bare(LogicalKey::Char('F')),
            KeyChord::new(LogicalKey::Char('f'), ModifiersState::NONE)
        );
        assert_eq!(
            KeyChord::secondary(LogicalKey::Char('K')),
            KeyChord::new(LogicalKey::Char('k'), ModifiersState::SECONDARY)
        );

        let base = InputBindings::default();
        let win_ctrl = ModifiersState::CONTROL.with_secondary(true);
        let mac_cmd = ModifiersState::META.with_secondary(true);
        let both_ctrl_meta = ModifiersState::CONTROL.with_meta(true).with_secondary(true);
        let toggle = KeyBinding::Action(CanvasKeyAction::ToggleCollapse);
        let focus = KeyBinding::Action(CanvasKeyAction::FocusSubtree);
        let zoom_in = KeyBinding::Shortcut(HostShortcut::ZoomIn);

        let map = KeymapOverrides::new()
            .with_bind(KeyChord::secondary(LogicalKey::Char('k')), toggle)
            .with_bind(
                KeyChord::new(
                    LogicalKey::Char('k'),
                    ModifiersState::SECONDARY.with_shift(true),
                ),
                focus,
            )
            .with_unbind(KeyChord::secondary(LogicalKey::Char('z')));

        // Cross-platform secondary chord matches Win/Linux Ctrl+K, macOS Cmd+K, and synthetic Secondary+K.
        for mods in [win_ctrl, mac_cmd, ModifiersState::SECONDARY] {
            assert_eq!(
                map.resolve(base, KeySample::new(LogicalKey::Char('k'), mods)),
                Some(toggle),
                "secondary chord must match {mods:?}"
            );
            // Shift+Secondary fallback preserves shift.
            assert_eq!(
                map.resolve(
                    base,
                    KeySample::new(LogicalKey::Char('K'), mods.with_shift(true))
                ),
                Some(focus),
                "shift+secondary chord must match {mods:?}"
            );
            // Unbinding Secondary+Z suppresses built-in Undo on Win/Linux, macOS, and synthetic modifiers.
            assert_eq!(
                map.resolve(base, KeySample::new(LogicalKey::Char('z'), mods)),
                None,
                "unbind(secondary('z')) must suppress Undo for {mods:?}"
            );
        }

        // Ctrl+Cmd+K must NOT spuriously collapse onto Secondary+K.
        assert_eq!(
            map.lookup(KeyChord::new(LogicalKey::Char('k'), both_ctrl_meta)),
            None
        );
        assert_eq!(
            map.resolve(base, KeySample::new(LogicalKey::Char('k'), both_ctrl_meta)),
            None
        );

        // Exact chord overrides portable secondary fallback, while other platforms still fall back.
        let exact_override = map.with_bind(KeyChord::new(LogicalKey::Char('k'), win_ctrl), zoom_in);
        assert_eq!(
            exact_override.resolve(base, KeySample::new(LogicalKey::Char('k'), win_ctrl)),
            Some(zoom_in)
        );
        assert_eq!(
            exact_override.resolve(base, KeySample::new(LogicalKey::Char('k'), mac_cmd)),
            Some(toggle)
        );

        // Explicit Control-only (secondary=false) binding stays exact and does not affect Meta+Secondary.
        let ctrl_only = KeymapOverrides::new().with_bind(
            KeyChord::new(LogicalKey::Char('j'), ModifiersState::CONTROL),
            focus,
        );
        assert_eq!(
            ctrl_only.resolve(
                base,
                KeySample::new(LogicalKey::Char('j'), ModifiersState::CONTROL)
            ),
            Some(focus)
        );
        assert_eq!(
            ctrl_only.resolve(base, KeySample::new(LogicalKey::Char('j'), mac_cmd)),
            None
        );
    }
}
