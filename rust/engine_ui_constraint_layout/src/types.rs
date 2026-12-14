//! `#[repr(C)]` mirrors of the types in `src/engine/ui/layout/constraint_layout.h`
//! and of the private solver types in `constraint_layout.c`.
//!
//! The C enums are carried as plain `u32` fields (GCC gives an enum with only
//! non-negative values an `unsigned int` representation), so any value a C
//! caller stores is representable.

use core::ffi::{c_char, c_void};

/// `ConstraintStrength` (a C enum).
pub type ConstraintStrength = u32;
/// Weakest strength, easily broken.
pub const CONSTRAINT_STRENGTH_WEAK: ConstraintStrength = 1;
/// Default strength for preferred values.
pub const CONSTRAINT_STRENGTH_MEDIUM: ConstraintStrength = 10;
/// Strength for important constraints.
pub const CONSTRAINT_STRENGTH_STRONG: ConstraintStrength = 100;
/// Absolute constraints that must hold.
pub const CONSTRAINT_STRENGTH_REQUIRED: ConstraintStrength = 1000;

/// `ConstraintOperator` (a C enum).
pub type ConstraintOperator = u32;
/// `lhs == rhs`.
pub const CONSTRAINT_EQ: ConstraintOperator = 0;
/// `lhs <= rhs`.
pub const CONSTRAINT_LE: ConstraintOperator = 1;
/// `lhs >= rhs`.
pub const CONSTRAINT_GE: ConstraintOperator = 2;

/// `ConstraintVariableType` (a C enum).
pub type ConstraintVariableType = u32;
/// Left position.
pub const VAR_X: ConstraintVariableType = 0;
/// Top position.
pub const VAR_Y: ConstraintVariableType = 1;
/// Width.
pub const VAR_WIDTH: ConstraintVariableType = 2;
/// Height.
pub const VAR_HEIGHT: ConstraintVariableType = 3;
/// Right edge (x + width).
pub const VAR_RIGHT: ConstraintVariableType = 4;
/// Bottom edge (y + height).
pub const VAR_BOTTOM: ConstraintVariableType = 5;
/// Center X position.
pub const VAR_CENTER_X: ConstraintVariableType = 6;
/// Center Y position.
pub const VAR_CENTER_Y: ConstraintVariableType = 7;

/// `ConstraintVariable`: a value that can be constrained.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ConstraintVariable {
    /// Unique id (from a global counter).
    pub id: u32,
    /// Which property of the element this is.
    pub type_: ConstraintVariableType,
    /// Owning element id.
    pub element_id: u32,
    /// Value computed by the solver.
    pub current_value: f32,
    /// External variables are resolved by the host.
    pub is_external: bool,
}

/// `ConstraintExpression`: sum of (coefficient * variable) + constant.
#[repr(C)]
#[derive(Debug)]
pub struct ConstraintExpression {
    /// Variable pointers (`malloc`ed).
    pub variables: *mut *mut ConstraintVariable,
    /// Coefficients, parallel to `variables` (`malloc`ed).
    pub coefficients: *mut f32,
    /// Terms in use.
    pub var_count: u32,
    /// Allocated terms.
    pub var_capacity: u32,
    /// Constant term.
    pub constant: f32,
}

/// `Constraint`: a single constraint in the solver.
#[repr(C)]
#[derive(Debug)]
pub struct Constraint {
    /// Unique id (from a global counter).
    pub id: u32,
    /// Left-hand side.
    pub lhs: ConstraintExpression,
    /// Relationship operator (`operator` in C).
    pub operator_: ConstraintOperator,
    /// Right-hand side.
    pub rhs: ConstraintExpression,
    /// Priority.
    pub strength: ConstraintStrength,
    /// Inactive constraints are skipped by the solver.
    pub is_active: bool,
    /// Solver-specific data; always NULL.
    pub internal_data: *mut c_void,
}

/// `ConstraintElement`: a UI element with constraint layout properties.
#[repr(C)]
#[derive(Debug)]
pub struct ConstraintElement {
    /// Unique id (from a global counter).
    pub id: u32,
    /// `strdup`ed name or NULL.
    pub name: *const c_char,
    /// Copy of the layouter's x variable.
    pub var_x: ConstraintVariable,
    /// Copy of the layouter's y variable.
    pub var_y: ConstraintVariable,
    /// Copy of the layouter's width variable.
    pub var_width: ConstraintVariable,
    /// Copy of the layouter's height variable.
    pub var_height: ConstraintVariable,
    /// Copy of the layouter's right variable.
    pub var_right: ConstraintVariable,
    /// Copy of the layouter's bottom variable.
    pub var_bottom: ConstraintVariable,
    /// Copy of the layouter's center x variable.
    pub var_center_x: ConstraintVariable,
    /// Copy of the layouter's center y variable.
    pub var_center_y: ConstraintVariable,
    /// Constraints owned by this element (the derived ones).
    pub constraints: *mut *mut Constraint,
    /// Constraints in use.
    pub constraint_count: u32,
    /// Allocated constraint slots.
    pub constraint_capacity: u32,
    /// Minimum width.
    pub min_width: f32,
    /// Minimum height.
    pub min_height: f32,
    /// Maximum width.
    pub max_width: f32,
    /// Maximum height.
    pub max_height: f32,
    /// Preferred width.
    pub preferred_width: f32,
    /// Preferred height.
    pub preferred_height: f32,
    /// Top margin.
    pub margin_top: f32,
    /// Right margin.
    pub margin_right: f32,
    /// Bottom margin.
    pub margin_bottom: f32,
    /// Left margin.
    pub margin_left: f32,
    /// Top padding.
    pub padding_top: f32,
    /// Right padding.
    pub padding_right: f32,
    /// Bottom padding.
    pub padding_bottom: f32,
    /// Left padding.
    pub padding_left: f32,
    /// Intrinsic (content) width.
    pub intrinsic_width: f32,
    /// Intrinsic (content) height.
    pub intrinsic_height: f32,
    /// Parent element or NULL.
    pub parent: *mut ConstraintElement,
    /// Child pointers (`malloc`ed).
    pub children: *mut *mut ConstraintElement,
    /// Children in use.
    pub child_count: u32,
    /// Allocated child slots.
    pub child_capacity: u32,
    /// Properties changed since the last layout.
    pub is_dirty: bool,
    /// Layout must be recomputed.
    pub needs_layout: bool,
    /// Visibility.
    pub is_visible: bool,
    /// Incremented on invalidation.
    pub generation: u32,
}

/// `LayoutCacheEntry`: a cached layout result.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LayoutCacheEntry {
    /// Element id.
    pub element_id: u32,
    /// Element generation the entry was computed for.
    pub generation: u32,
    /// Cached x.
    pub x: f32,
    /// Cached y.
    pub y: f32,
    /// Cached width.
    pub width: f32,
    /// Cached height.
    pub height: f32,
    /// Entry validity.
    pub is_valid: bool,
}

/// `LayoutCache`: list of cached layouts.
#[repr(C)]
#[derive(Debug)]
pub struct LayoutCache {
    /// Entries (`malloc`ed).
    pub entries: *mut LayoutCacheEntry,
    /// Entries in use.
    pub entry_count: u32,
    /// Allocated entries.
    pub entry_capacity: u32,
}

/// `ConstraintLayouter`: the main constraint solver object.
#[repr(C)]
#[derive(Debug)]
pub struct ConstraintLayouter {
    /// Variables owned by the layouter.
    pub variables: *mut *mut ConstraintVariable,
    /// Variables in use.
    pub variable_count: u32,
    /// Allocated variable slots.
    pub variable_capacity: u32,
    /// Constraints owned by the layouter.
    pub constraints: *mut *mut Constraint,
    /// Constraints in use.
    pub constraint_count: u32,
    /// Allocated constraint slots.
    pub constraint_capacity: u32,
    /// Elements owned by the layouter.
    pub elements: *mut *mut ConstraintElement,
    /// Elements in use.
    pub element_count: u32,
    /// Allocated element slots.
    pub element_capacity: u32,
    /// Simplex tableau (a private `SimplexTableau`).
    pub tableau: *mut c_void,
    /// Expression cache; never set.
    pub expression_cache: *mut c_void,
    /// Layout cache.
    pub layout_cache: *mut LayoutCache,
    /// Incremented on each solve and full invalidation.
    pub current_generation: u32,
    /// Set when constraints change.
    pub needs_rebuild: bool,
    /// Never set.
    pub is_solving: bool,
    /// Iterations used by the last solve.
    pub iteration_count: u32,
    /// Never written by the solver.
    pub solve_time_ms: f32,
    /// Tolerance for floating-point comparisons.
    pub epsilon: f32,
    /// Max solver iterations.
    pub max_iterations: u32,
    /// Print solver statistics on each solve.
    pub enable_debug: bool,
}

/// `TableauEntry` (private in C).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TableauEntry {
    /// Variable of the term.
    pub var: *mut ConstraintVariable,
    /// Coefficient of the term.
    pub coefficient: f32,
}

/// `TableauRow` (private in C).
#[repr(C)]
#[derive(Debug)]
pub struct TableauRow {
    /// Terms (`malloc`ed).
    pub entries: *mut TableauEntry,
    /// Terms in use.
    pub entry_count: u32,
    /// Allocated terms.
    pub entry_capacity: u32,
    /// Row constant.
    pub constant: f32,
}

/// `SimplexTableau` (private in C).
#[repr(C)]
#[derive(Debug)]
pub struct SimplexTableau {
    /// Rows (`malloc`ed).
    pub rows: *mut TableauRow,
    /// Rows in use.
    pub row_count: u32,
    /// Allocated rows.
    pub row_capacity: u32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<ConstraintVariable>() == 20);
    assert!(size_of::<ConstraintExpression>() == 32);
    assert!(size_of::<Constraint>() == 96);
    assert!(size_of::<LayoutCacheEntry>() == 28);
    assert!(size_of::<ConstraintElement>() == 288);
    assert!(size_of::<ConstraintLayouter>() == 104);
    assert!(size_of::<TableauRow>() == 24);
};
