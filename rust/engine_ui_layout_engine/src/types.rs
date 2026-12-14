//! `#[repr(C)]` mirrors of the types in `ui/core/ui_layout_engine.h`.
//!
//! The C enums are plain `u32` aliases with constants, so out-of-range values
//! written by C callers pass through exactly as in C.

use core::ffi::{c_char, c_void};

/// `BoxSizing` (CSS box-sizing).
pub type BoxSizing = u32;
/// Width/height include only content.
pub const BOX_SIZING_CONTENT_BOX: BoxSizing = 0;
/// Width/height include padding and border.
pub const BOX_SIZING_BORDER_BOX: BoxSizing = 1;

/// `AnchorPreset` (Unity/Unreal-style positioning).
pub type AnchorPreset = u32;
/// Anchored to the top-left corner.
pub const ANCHOR_TOP_LEFT: AnchorPreset = 0;
/// Anchored to the top centre.
pub const ANCHOR_TOP_CENTER: AnchorPreset = 1;
/// Anchored to the top-right corner.
pub const ANCHOR_TOP_RIGHT: AnchorPreset = 2;
/// Anchored to the middle of the left edge.
pub const ANCHOR_MIDDLE_LEFT: AnchorPreset = 3;
/// Anchored to the centre.
pub const ANCHOR_MIDDLE_CENTER: AnchorPreset = 4;
/// Anchored to the middle of the right edge.
pub const ANCHOR_MIDDLE_RIGHT: AnchorPreset = 5;
/// Anchored to the bottom-left corner.
pub const ANCHOR_BOTTOM_LEFT: AnchorPreset = 6;
/// Anchored to the bottom centre.
pub const ANCHOR_BOTTOM_CENTER: AnchorPreset = 7;
/// Anchored to the bottom-right corner.
pub const ANCHOR_BOTTOM_RIGHT: AnchorPreset = 8;
/// Stretched horizontally, fixed vertically.
pub const ANCHOR_STRETCH_HORIZONTAL: AnchorPreset = 9;
/// Stretched vertically, fixed horizontally.
pub const ANCHOR_STRETCH_VERTICAL: AnchorPreset = 10;
/// Stretched in both dimensions.
pub const ANCHOR_STRETCH_BOTH: AnchorPreset = 11;
/// Custom anchor configuration.
pub const ANCHOR_CUSTOM: AnchorPreset = 12;

/// `DockMode`.
pub type DockMode = u32;
/// No docking.
pub const DOCK_NONE: DockMode = 0;
/// Dock to the top edge.
pub const DOCK_TOP: DockMode = 1;
/// Dock to the bottom edge.
pub const DOCK_BOTTOM: DockMode = 2;
/// Dock to the left edge.
pub const DOCK_LEFT: DockMode = 3;
/// Dock to the right edge.
pub const DOCK_RIGHT: DockMode = 4;
/// Fill the whole parent.
pub const DOCK_FILL: DockMode = 5;

/// `BreakpointType`.
pub type BreakpointType = u32;
/// Below 600 px.
pub const BREAKPOINT_MOBILE: BreakpointType = 0;
/// 600 to 1024 px.
pub const BREAKPOINT_TABLET: BreakpointType = 1;
/// 1024 to 1920 px.
pub const BREAKPOINT_DESKTOP: BreakpointType = 2;
/// Above 1920 px.
pub const BREAKPOINT_WIDE: BreakpointType = 3;
/// Custom breakpoint.
pub const BREAKPOINT_CUSTOM: BreakpointType = 4;

/// `UIRect`: layout bounds.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// `UISize`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UISize {
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// `UIBoxEdges`: margin, padding or border widths.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIBoxEdges {
    /// Top edge.
    pub top: f32,
    /// Right edge.
    pub right: f32,
    /// Bottom edge.
    pub bottom: f32,
    /// Left edge.
    pub left: f32,
}

/// `UIAnchor`: normalized anchors plus a pixel offset.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIAnchor {
    /// Normalized anchor min X (0-1).
    pub min_x: f32,
    /// Normalized anchor max X (0-1).
    pub max_x: f32,
    /// Normalized anchor min Y (0-1).
    pub min_y: f32,
    /// Normalized anchor max Y (0-1).
    pub max_y: f32,
    /// Pixel offset from the anchor, X.
    pub offset_x: f32,
    /// Pixel offset from the anchor, Y.
    pub offset_y: f32,
}

/// `UIBreakpoint`: a responsive breakpoint.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UIBreakpoint {
    /// Breakpoint kind.
    pub type_: BreakpointType,
    /// Smallest matching viewport width.
    pub min_width: f32,
    /// Largest matching viewport width.
    pub max_width: f32,
    /// Scale factor (only printed).
    pub scale_factor: f32,
    /// Name (only printed).
    pub name: [c_char; 32],
}

/// `UILayoutMeasureResult`: desired size from the measure pass.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UILayoutMeasureResult {
    /// Desired width.
    pub desired_width: f32,
    /// Desired height.
    pub desired_height: f32,
    /// Distance from the top to the text baseline (always 0).
    pub baseline_offset: f32,
    /// Whether the result is cached.
    pub is_cached: bool,
    /// Engine frame the result was cached in.
    pub cache_frame: u32,
}

/// `UILayoutArrangeResult`: final layout from the arrange pass.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UILayoutArrangeResult {
    /// Rect the element was given.
    pub final_rect: UIRect,
    /// Rect excluding margin, border and padding.
    pub content_rect: UIRect,
    /// Whether the content rect has a positive area.
    pub is_visible: bool,
    /// Never set.
    pub is_clipped: bool,
}

/// `UILayoutElement`.
#[repr(C)]
#[derive(Debug)]
pub struct UILayoutElement {
    /// Unique id from a global counter.
    pub id: u32,
    /// `strdup`ed name.
    pub name: *mut c_char,
    /// Parent element or NULL.
    pub parent: *mut UILayoutElement,
    /// Child pointers (`malloc`ed).
    pub children: *mut *mut UILayoutElement,
    /// Number of children.
    pub child_count: u32,
    /// Capacity of `children`.
    pub child_capacity: u32,
    /// Margin.
    pub margin: UIBoxEdges,
    /// Padding.
    pub padding: UIBoxEdges,
    /// Border.
    pub border: UIBoxEdges,
    /// Box sizing mode.
    pub box_sizing: BoxSizing,
    /// Minimum width.
    pub min_width: f32,
    /// Maximum width.
    pub max_width: f32,
    /// Minimum height.
    pub min_height: f32,
    /// Maximum height.
    pub max_height: f32,
    /// Preferred width (negative means auto).
    pub preferred_width: f32,
    /// Preferred height (negative means auto).
    pub preferred_height: f32,
    /// Anchor preset.
    pub anchor_preset: AnchorPreset,
    /// Anchor configuration.
    pub anchor: UIAnchor,
    /// Dock mode.
    pub dock: DockMode,
    /// Last measure result.
    pub measure_result: UILayoutMeasureResult,
    /// Last arrange result.
    pub arrange_result: UILayoutArrangeResult,
    /// Dirty flag.
    pub is_dirty: bool,
    /// Needs a measure pass.
    pub needs_measure: bool,
    /// Needs an arrange pass.
    pub needs_arrange: bool,
    /// Responsive breakpoint index (never used).
    pub active_breakpoint_index: u32,
    /// User data.
    pub user_data: *mut c_void,
}

/// `UILayoutEngine`.
#[repr(C)]
#[derive(Debug)]
pub struct UILayoutEngine {
    /// Unique id from a global counter.
    pub id: u32,
    /// Set by create.
    pub initialized: bool,
    /// Root element (never set by the engine itself).
    pub root: *mut UILayoutElement,
    /// Viewport width.
    pub viewport_width: f32,
    /// Viewport height.
    pub viewport_height: f32,
    /// DPI scale applied in the measure pass.
    pub viewport_dpi_scale: f32,
    /// Breakpoints (`malloc`ed).
    pub breakpoints: *mut UIBreakpoint,
    /// Number of breakpoints.
    pub breakpoint_count: u32,
    /// Capacity of `breakpoints`.
    pub breakpoint_capacity: u32,
    /// Index of the active breakpoint.
    pub active_breakpoint_index: u32,
    /// Frame used to validate the measure cache (never advanced).
    pub current_frame: u32,
    /// Measure passes run.
    pub total_measure_passes: u32,
    /// Arrange passes run.
    pub total_arrange_passes: u32,
    /// Measure time while profiling.
    pub total_measure_time_ms: f32,
    /// Arrange time while profiling.
    pub total_arrange_time_ms: f32,
    /// Measure cache hits.
    pub measure_cache_hits: u32,
    /// Measure cache misses.
    pub measure_cache_misses: u32,
    /// Measure caching enabled.
    pub enable_caching: bool,
    /// Profiling enabled.
    pub enable_profiling: bool,
    /// Debug output enabled.
    pub enable_debug: bool,
}
