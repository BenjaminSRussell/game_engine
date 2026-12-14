//! `#[repr(C)]` mirrors of the C types the solver reads and writes:
//! `ui/ui_types.h` (`UIElement` and its parts) and `layout_solver.h`.
//!
//! Field order and types follow the C headers exactly, so pointers handed over
//! by C code can be read in place. The solver only touches a few `UIElement`
//! fields, but the whole struct is mirrored so every offset is right.

use core::ffi::{c_char, c_void};

/// `LayoutType` (a C enum, so an `unsigned int` on the targets we build for).
pub type LayoutType = u32;
/// `LAYOUT_TYPE_NONE`.
pub const LAYOUT_TYPE_NONE: LayoutType = 0;
/// `LAYOUT_TYPE_FLEX`: the element is a `FlexboxContainer`.
pub const LAYOUT_TYPE_FLEX: LayoutType = 1;
/// `LAYOUT_TYPE_GRID`: the element is a `GridContainer`.
pub const LAYOUT_TYPE_GRID: LayoutType = 2;
/// `LAYOUT_TYPE_CONSTRAINT`: not integrated yet; the solver skips it.
pub const LAYOUT_TYPE_CONSTRAINT: LayoutType = 3;

/// `BoxEdges`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxEdges {
    /// Top edge.
    pub top: f32,
    /// Right edge.
    pub right: f32,
    /// Bottom edge.
    pub bottom: f32,
    /// Left edge.
    pub left: f32,
}

/// `Size`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// `Position`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    /// X.
    pub x: f32,
    /// Y.
    pub y: f32,
}

/// `FlexItem`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlexItem {
    /// Flex grow factor.
    pub grow: f32,
    /// Flex shrink factor.
    pub shrink: f32,
    /// Flex basis (negative means auto).
    pub basis: f32,
    /// `AlignSelf` enum.
    pub align_self: u32,
    /// Minimum width.
    pub min_width: f32,
    /// Maximum width.
    pub max_width: f32,
    /// Minimum height.
    pub min_height: f32,
    /// Maximum height.
    pub max_height: f32,
}

/// `GridArea`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GridArea {
    /// First column line.
    pub column_start: i32,
    /// Last column line.
    pub column_end: i32,
    /// First row line.
    pub row_start: i32,
    /// Last row line.
    pub row_end: i32,
    /// Area name, NUL-terminated.
    pub name: [c_char; 64],
}

/// The anonymous union behind `GridPlacement::column_position` and
/// `row_position`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union GridPositionValue {
    /// `GRID_POSITION_LINE`.
    pub line: i32,
    /// `GRID_POSITION_SPAN`.
    pub span: i32,
    /// `GRID_POSITION_AREA`.
    pub area: GridArea,
}

/// `GridPlacement`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GridPlacement {
    /// `GridPositionType` of the column.
    pub column_position_type: u32,
    /// `GridPositionType` of the row.
    pub row_position_type: u32,
    /// Column line, span or area.
    pub column_position: GridPositionValue,
    /// Row line, span or area.
    pub row_position: GridPositionValue,
    /// `GridAlign`.
    pub justify_self: u32,
    /// `GridAlign`.
    pub align_self: u32,
}

/// `LayoutResult`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutResult {
    /// Position relative to the parent.
    pub position: Position,
    /// Size given by the parent's layout.
    pub size: Size,
    /// Visibility flag of the result.
    pub visible: bool,
    /// Baseline offset.
    pub baseline_offset: f32,
    /// Computed x.
    pub computed_x: f32,
    /// Computed y.
    pub computed_y: f32,
    /// Computed width.
    pub computed_width: f32,
    /// Computed height.
    pub computed_height: f32,
}

/// `struct UIElement`. `FlexboxContainer` and `GridContainer` start with one.
#[repr(C)]
pub struct UIElement {
    /// Element id (the solver hands it to the invalidation system).
    pub id: u32,
    /// Heap name, may be NULL.
    pub name: *mut c_char,
    /// Which layout algorithm lays out this element's children.
    pub layout_type: LayoutType,
    /// Flex item properties.
    pub flex_item: FlexItem,
    /// Grid item placement.
    pub grid_item: GridPlacement,
    /// Layout output.
    pub layout: LayoutResult,
    /// Margin.
    pub margin: BoxEdges,
    /// Padding.
    pub padding: BoxEdges,
    /// Border.
    pub border: BoxEdges,
    /// Minimum size.
    pub min_size: Size,
    /// Maximum size.
    pub max_size: Size,
    /// Preferred size.
    pub preferred_size: Size,
    /// Parent element.
    pub parent: *mut UIElement,
    /// Child array (`child_count` entries).
    pub children: *mut *mut UIElement,
    /// Number of children.
    pub child_count: u32,
    /// Capacity of `children`.
    pub child_capacity: u32,
    /// Hidden elements (and their subtrees) are skipped by the solver.
    pub visible: bool,
    /// Dirty flag.
    pub dirty: bool,
    /// Measured flag.
    pub measured: bool,
    /// Z order.
    pub z_index: i32,
    /// Opaque user pointer.
    pub user_data: *mut c_void,
}

/// `LayoutInvalidationSystem` (`layout_invalidation.h`), only ever handled by
/// pointer here.
#[repr(C)]
pub struct LayoutInvalidationSystem {
    _opaque: [u8; 0],
}

/// `LayoutSolverStats`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutSolverStats {
    /// Visible elements visited.
    pub total_elements_processed: u32,
    /// Flex and grid containers laid out.
    pub total_layouts_computed: u32,
    /// Never written by the solver (kept for the C layout).
    pub cache_hits: u32,
    /// Accumulated solve time from `get_time_nanos`, in milliseconds.
    pub total_time_ms: f32,
}

/// `LayoutSolver`.
#[repr(C)]
pub struct LayoutSolver {
    /// Optional invalidation system; NULL means none.
    pub invalidation_system: *mut LayoutInvalidationSystem,
    /// Statistics.
    pub stats: LayoutSolverStats,
    /// Logs the start and end of every solve when set.
    pub debug_mode: bool,
}
