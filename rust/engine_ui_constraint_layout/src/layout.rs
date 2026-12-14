//! The exported functions of `constraint_layout.c`, plus its private helpers.
//!
//! Memory comes from the C allocator (`malloc`/`realloc`/`free`/`strdup`), so
//! objects stay interchangeable with C code that frees them. Capacities and
//! growth steps match C exactly, because they are visible in the public
//! structs.

use core::ffi::{c_char, c_void};
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::types::*;

static NEXT_VARIABLE_ID: AtomicU32 = AtomicU32::new(1);
static NEXT_CONSTRAINT_ID: AtomicU32 = AtomicU32::new(1);
static NEXT_ELEMENT_ID: AtomicU32 = AtomicU32::new(1);

/// `g_next_*_id++`: returns the current value and advances it (wrapping like
/// a C `uint32_t`).
fn next_id(counter: &AtomicU32) -> u32 {
    counter.fetch_add(1, Ordering::Relaxed)
}

/// `malloc(sizeof(T) * count)`. C does not check for NULL and would crash on
/// the first write; the port aborts instead.
unsafe fn alloc<T>(count: usize) -> *mut T {
    // SAFETY: plain C allocation.
    let p = unsafe { libc::malloc(size_of::<T>() * count) }.cast::<T>();
    if p.is_null() {
        std::process::abort();
    }
    p
}

/// `realloc(p, sizeof(T) * count)`, aborting on failure like `alloc`.
unsafe fn grow<T>(p: *mut T, count: usize) -> *mut T {
    // SAFETY: `p` is NULL or came from the C allocator.
    let q = unsafe { libc::realloc(p.cast::<c_void>(), size_of::<T>() * count) }.cast::<T>();
    if q.is_null() {
        std::process::abort();
    }
    q
}

unsafe fn free<T>(p: *mut T) {
    // SAFETY: `p` is NULL or came from the C allocator.
    unsafe { libc::free(p.cast::<c_void>()) }
}

/// `strdup` through `malloc` (MSVC has no `strdup` symbol), so `free`
/// releases it as in C.
unsafe fn strdup(s: *const c_char) -> *const c_char {
    // SAFETY: `s` is a NUL-terminated C string.
    unsafe {
        let n = libc::strlen(s) + 1;
        let p = alloc::<c_char>(n);
        ptr::copy_nonoverlapping(s, p, n);
        p
    }
}

/* ------------------------------------------------------------ expressions */

/// `expression_create`.
unsafe fn expression_create() -> ConstraintExpression {
    let var_capacity = 8u32;
    ConstraintExpression {
        // SAFETY: plain allocations.
        variables: unsafe { alloc(var_capacity as usize) },
        coefficients: unsafe { alloc(var_capacity as usize) },
        var_count: 0,
        var_capacity,
        constant: 0.0,
    }
}

/// `expression_destroy`.
unsafe fn expression_destroy(expr: &mut ConstraintExpression) {
    if !expr.variables.is_null() {
        // SAFETY: owned allocation.
        unsafe { free(expr.variables) };
        expr.variables = ptr::null_mut();
    }
    if !expr.coefficients.is_null() {
        // SAFETY: owned allocation.
        unsafe { free(expr.coefficients) };
        expr.coefficients = ptr::null_mut();
    }
    expr.var_count = 0;
    expr.var_capacity = 0;
}

/// `expression_add_term`: merges with an existing term of the same variable
/// id, otherwise appends (doubling the capacity when full).
unsafe fn expression_add_term(
    expr: &mut ConstraintExpression,
    var: *mut ConstraintVariable,
    coeff: f32,
) {
    // SAFETY (whole fn): `var` and every stored variable are valid; the
    // arrays hold `var_capacity` slots.
    unsafe {
        let id = (*var).id;
        for i in 0..expr.var_count as usize {
            if (**expr.variables.add(i)).id == id {
                *expr.coefficients.add(i) += coeff;
                return;
            }
        }
        if expr.var_count >= expr.var_capacity {
            expr.var_capacity = expr.var_capacity.wrapping_mul(2);
            expr.variables = grow(expr.variables, expr.var_capacity as usize);
            expr.coefficients = grow(expr.coefficients, expr.var_capacity as usize);
        }
        *expr.variables.add(expr.var_count as usize) = var;
        *expr.coefficients.add(expr.var_count as usize) = coeff;
        expr.var_count += 1;
    }
}

/// `expression_copy`.
unsafe fn expression_copy(src: &ConstraintExpression) -> ConstraintExpression {
    // SAFETY (whole fn): `src` arrays hold `var_count` entries.
    unsafe {
        let mut dest = expression_create();
        dest.constant = src.constant;
        dest.var_count = src.var_count;
        if dest.var_count > dest.var_capacity {
            dest.var_capacity = dest.var_count.wrapping_add(4);
            dest.variables = grow(dest.variables, dest.var_capacity as usize);
            dest.coefficients = grow(dest.coefficients, dest.var_capacity as usize);
        }
        let n = src.var_count as usize;
        if n > 0 {
            ptr::copy_nonoverlapping(src.variables, dest.variables, n);
            ptr::copy_nonoverlapping(src.coefficients, dest.coefficients, n);
        }
        dest
    }
}

/* ------------------------------------------------------------- variables */

/// `layouter_get_or_create_variable`: finds the layouter variable of
/// (`type_`, `element_id`) or creates it.
unsafe fn get_or_create_variable(
    layouter: &mut ConstraintLayouter,
    type_: ConstraintVariableType,
    element_id: u32,
) -> *mut ConstraintVariable {
    // SAFETY (whole fn): the layouter's array holds `variable_capacity` slots
    // and its first `variable_count` entries are valid.
    unsafe {
        for i in 0..layouter.variable_count as usize {
            let var = *layouter.variables.add(i);
            if (*var).type_ == type_ && (*var).element_id == element_id {
                return var;
            }
        }
        let var = alloc::<ConstraintVariable>(1);
        var.write(ConstraintVariable {
            id: next_id(&NEXT_VARIABLE_ID),
            type_,
            element_id,
            current_value: 0.0,
            is_external: false,
        });
        if layouter.variable_count >= layouter.variable_capacity {
            layouter.variable_capacity = if layouter.variable_capacity != 0 {
                layouter.variable_capacity.wrapping_mul(2)
            } else {
                16
            };
            layouter.variables = grow(layouter.variables, layouter.variable_capacity as usize);
        }
        *layouter.variables.add(layouter.variable_count as usize) = var;
        layouter.variable_count += 1;
        var
    }
}

/* --------------------------------------------------------------- tableau */

unsafe fn tableau_create() -> *mut SimplexTableau {
    // SAFETY: plain allocations.
    unsafe {
        let t = alloc::<SimplexTableau>(1);
        let row_capacity = 16u32;
        t.write(SimplexTableau {
            rows: alloc(row_capacity as usize),
            row_count: 0,
            row_capacity,
        });
        t
    }
}

unsafe fn tableau_destroy(t: *mut SimplexTableau) {
    if t.is_null() {
        return;
    }
    // SAFETY: `t` is a tableau created by `tableau_create` (or the C one).
    unsafe {
        for i in 0..(*t).row_count as usize {
            let row = (*t).rows.add(i);
            if !(*row).entries.is_null() {
                free((*row).entries);
            }
        }
        free((*t).rows);
        free(t);
    }
}

unsafe fn tableau_add_row(t: &mut SimplexTableau, expr: &ConstraintExpression, constant: f32) {
    // SAFETY (whole fn): `rows` holds `row_capacity` slots; `expr` arrays hold
    // `var_count` entries.
    unsafe {
        if t.row_count >= t.row_capacity {
            t.row_capacity = t.row_capacity.wrapping_mul(2);
            t.rows = grow(t.rows, t.row_capacity as usize);
        }
        let row = &mut *t.rows.add(t.row_count as usize);
        t.row_count += 1;
        row.entry_capacity = 8;
        row.entries = alloc(row.entry_capacity as usize);
        row.entry_count = expr.var_count;
        row.constant = constant;
        if row.entry_count > row.entry_capacity {
            row.entry_capacity = row.entry_count.wrapping_add(4);
            row.entries = grow(row.entries, row.entry_capacity as usize);
        }
        for i in 0..expr.var_count as usize {
            *row.entries.add(i) = TableauEntry {
                var: *expr.variables.add(i),
                coefficient: *expr.coefficients.add(i),
            };
        }
    }
}

unsafe fn tableau_normalize_rows(t: &mut SimplexTableau) {
    // SAFETY (whole fn): every row holds `entry_count` entries.
    unsafe {
        for i in 0..t.row_count as usize {
            let row = &mut *t.rows.add(i);
            if row.entry_count > 0 {
                let leading = (*row.entries).coefficient;
                if leading.abs() > 1e-10 {
                    for j in 0..row.entry_count as usize {
                        (*row.entries.add(j)).coefficient /= leading;
                    }
                    row.constant /= leading;
                }
            }
        }
    }
}

/* --------------------------------------------------------------- solving */

/// `solve_constraints_cassowary`: despite the name, only equality
/// constraints with a single variable produce values; inequalities only
/// decide convergence from their constants.
unsafe fn solve_constraints(layouter: &mut ConstraintLayouter) -> bool {
    // SAFETY (whole fn): the layouter's arrays and constraints are valid.
    unsafe {
        if layouter.tableau.is_null() {
            layouter.tableau = tableau_create().cast::<c_void>();
        }
        let tableau = &mut *layouter.tableau.cast::<SimplexTableau>();

        for i in 0..tableau.row_count as usize {
            let row = &mut *tableau.rows.add(i);
            if !row.entries.is_null() {
                free(row.entries);
                row.entries = ptr::null_mut();
            }
        }
        tableau.row_count = 0;

        let mut iteration = 0u32;
        let mut converged = false;
        while iteration < layouter.max_iterations && !converged {
            converged = true;
            for i in 0..layouter.constraint_count as usize {
                let c = &**layouter.constraints.add(i);
                if !c.is_active {
                    continue;
                }
                let mut equation = expression_create();
                for j in 0..c.lhs.var_count as usize {
                    expression_add_term(
                        &mut equation,
                        *c.lhs.variables.add(j),
                        *c.lhs.coefficients.add(j),
                    );
                }
                for j in 0..c.rhs.var_count as usize {
                    expression_add_term(
                        &mut equation,
                        *c.rhs.variables.add(j),
                        -*c.rhs.coefficients.add(j),
                    );
                }
                let constant = c.rhs.constant - c.lhs.constant;
                match c.operator_ {
                    CONSTRAINT_EQ => tableau_add_row(tableau, &equation, constant),
                    // `c <= d` / `c >= d`: only the constants are checked.
                    CONSTRAINT_LE if constant > layouter.epsilon => converged = false,
                    CONSTRAINT_GE if constant < -layouter.epsilon => converged = false,
                    _ => {}
                }
                expression_destroy(&mut equation);
            }
            if converged {
                break;
            }
            iteration += 1;
        }

        tableau_normalize_rows(tableau);

        for i in 0..layouter.variable_count as usize {
            let var = *layouter.variables.add(i);
            for j in 0..tableau.row_count as usize {
                let row = &*tableau.rows.add(j);
                if row.entry_count == 1
                    && ((*row.entries).coefficient - 1.0).abs() < layouter.epsilon
                    && (*(*row.entries).var).id == (*var).id
                {
                    (*var).current_value = row.constant;
                    break;
                }
            }
        }

        layouter.iteration_count = iteration;
        converged || iteration >= layouter.max_iterations
    }
}

/// `setup_derived_constraints`: adds `right = x + width` and
/// `bottom = y + height` to the element's own constraint list, over the
/// element's embedded variable copies. (The center constraints the C comment
/// mentions are not created.)
unsafe fn setup_derived_constraints(element: *mut ConstraintElement) {
    // SAFETY (whole fn): `element` is valid; its constraint array holds
    // `constraint_capacity` slots.
    unsafe {
        let derived = [
            (
                &raw mut (*element).var_right,
                &raw mut (*element).var_x,
                &raw mut (*element).var_width,
            ),
            (
                &raw mut (*element).var_bottom,
                &raw mut (*element).var_y,
                &raw mut (*element).var_height,
            ),
        ];
        for (k, (out, a, b)) in derived.into_iter().enumerate() {
            let mut lhs = expression_create();
            expression_add_term(&mut lhs, out, 1.0);
            let mut rhs = expression_create();
            expression_add_term(&mut rhs, a, 1.0);
            expression_add_term(&mut rhs, b, 1.0);

            let c = alloc::<Constraint>(1);
            c.write(Constraint {
                id: next_id(&NEXT_CONSTRAINT_ID),
                lhs,
                operator_: CONSTRAINT_EQ,
                rhs,
                strength: CONSTRAINT_STRENGTH_REQUIRED,
                is_active: true,
                internal_data: ptr::null_mut(),
            });

            let e = &mut *element;
            if e.constraint_count >= e.constraint_capacity {
                // C's first block falls back to 4 for a zero capacity; the
                // second block only doubles.
                e.constraint_capacity = if k == 0 && e.constraint_capacity == 0 {
                    4
                } else {
                    e.constraint_capacity.wrapping_mul(2)
                };
                e.constraints = grow(e.constraints, e.constraint_capacity as usize);
            }
            *e.constraints.add(e.constraint_count as usize) = c;
            e.constraint_count += 1;
        }
    }
}

/* ------------------------------------------------------ layouter lifecycle */

/// `constraint_layouter_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_create() -> *mut ConstraintLayouter {
    // SAFETY: plain allocations, fully initialised before use.
    unsafe {
        let l = alloc::<ConstraintLayouter>(1);
        ptr::write_bytes(l, 0, 1);
        let l = &mut *l;
        l.variable_capacity = 32;
        l.variables = alloc(l.variable_capacity as usize);
        l.constraint_capacity = 32;
        l.constraints = alloc(l.constraint_capacity as usize);
        l.element_capacity = 16;
        l.elements = alloc(l.element_capacity as usize);
        let cache = alloc::<LayoutCache>(1);
        cache.write(LayoutCache {
            entries: alloc(32),
            entry_count: 0,
            entry_capacity: 32,
        });
        l.layout_cache = cache;
        l.epsilon = 1e-6;
        l.max_iterations = 1000;
        l.enable_debug = false;
        l.current_generation = 0;
        l
    }
}

/// `constraint_layouter_destroy`. Like C, this frees the layouter's
/// constraints, variables, elements, tableau and cache, but not the
/// elements' own (derived) constraints nor their names: those leak in C too.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_destroy(layouter: *mut ConstraintLayouter) {
    if layouter.is_null() {
        return;
    }
    // SAFETY: `layouter` came from `constraint_layouter_create`.
    unsafe {
        let l = &mut *layouter;
        for i in 0..l.constraint_count as usize {
            let c = *l.constraints.add(i);
            expression_destroy(&mut (*c).lhs);
            expression_destroy(&mut (*c).rhs);
            free(c);
        }
        for i in 0..l.variable_count as usize {
            free(*l.variables.add(i));
        }
        for i in 0..l.element_count as usize {
            let e = *l.elements.add(i);
            free((*e).constraints);
            free((*e).children);
            free(e);
        }
        if !l.tableau.is_null() {
            tableau_destroy(l.tableau.cast::<SimplexTableau>());
        }
        if !l.layout_cache.is_null() {
            free((*l.layout_cache).entries);
            free(l.layout_cache);
        }
        free(l.variables);
        free(l.constraints);
        free(l.elements);
        free(layouter);
    }
}

/// `constraint_layouter_set_epsilon`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_set_epsilon(
    layouter: *mut ConstraintLayouter,
    epsilon: f32,
) {
    // SAFETY: NULL or a valid layouter.
    if let Some(l) = unsafe { layouter.as_mut() } {
        l.epsilon = epsilon;
    }
}

/// `constraint_layouter_set_max_iterations`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_set_max_iterations(
    layouter: *mut ConstraintLayouter,
    max_iterations: u32,
) {
    // SAFETY: NULL or a valid layouter.
    if let Some(l) = unsafe { layouter.as_mut() } {
        l.max_iterations = max_iterations;
    }
}

/// `constraint_layouter_enable_debug`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_enable_debug(
    layouter: *mut ConstraintLayouter,
    enable: bool,
) {
    // SAFETY: NULL or a valid layouter.
    if let Some(l) = unsafe { layouter.as_mut() } {
        l.enable_debug = enable;
    }
}

/* ------------------------------------------------------------- elements */

/// `constraint_element_create`. The element's `var_*` fields are value
/// copies of the layouter's variables (same ids), so the solver never
/// updates them; that is the C behaviour.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_create(
    layouter: *mut ConstraintLayouter,
    name: *const c_char,
) -> *mut ConstraintElement {
    if layouter.is_null() {
        // C asserts here (and dereferences NULL without asserts).
        return ptr::null_mut();
    }
    // SAFETY: `layouter` is valid; `name` is NULL or a C string.
    unsafe {
        let l = &mut *layouter;
        let element = alloc::<ConstraintElement>(1);
        ptr::write_bytes(element, 0, 1);
        let e = &mut *element;
        e.id = next_id(&NEXT_ELEMENT_ID);
        e.name = if name.is_null() {
            ptr::null()
        } else {
            strdup(name)
        };
        e.var_x = *get_or_create_variable(l, VAR_X, e.id);
        e.var_y = *get_or_create_variable(l, VAR_Y, e.id);
        e.var_width = *get_or_create_variable(l, VAR_WIDTH, e.id);
        e.var_height = *get_or_create_variable(l, VAR_HEIGHT, e.id);
        e.var_right = *get_or_create_variable(l, VAR_RIGHT, e.id);
        e.var_bottom = *get_or_create_variable(l, VAR_BOTTOM, e.id);
        e.var_center_x = *get_or_create_variable(l, VAR_CENTER_X, e.id);
        e.var_center_y = *get_or_create_variable(l, VAR_CENTER_Y, e.id);

        e.min_width = 0.0;
        e.min_height = 0.0;
        e.max_width = 10000.0;
        e.max_height = 10000.0;
        e.preferred_width = 0.0;
        e.preferred_height = 0.0;
        e.intrinsic_width = 0.0;
        e.intrinsic_height = 0.0;
        e.is_visible = true;
        e.is_dirty = true;
        e.needs_layout = true;
        e.generation = 0;

        e.constraint_capacity = 4;
        e.constraints = alloc(e.constraint_capacity as usize);
        e.constraint_count = 0;
        e.child_capacity = 8;
        e.children = alloc(e.child_capacity as usize);
        e.child_count = 0;

        if l.element_count >= l.element_capacity {
            l.element_capacity = l.element_capacity.wrapping_mul(2);
            l.elements = grow(l.elements, l.element_capacity as usize);
        }
        *l.elements.add(l.element_count as usize) = element;
        l.element_count += 1;

        setup_derived_constraints(element);
        l.needs_rebuild = true;
        element
    }
}

/// `constraint_element_destroy`: removes the element from the layouter by id
/// (swap-remove), then frees its constraints, arrays, name and itself. Its
/// layouter variables stay, and other elements' child arrays are not touched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_destroy(
    layouter: *mut ConstraintLayouter,
    element: *mut ConstraintElement,
) {
    if element.is_null() {
        return;
    }
    // SAFETY: `element` is valid; `layouter` is NULL or valid.
    unsafe {
        if let Some(l) = layouter.as_mut() {
            for i in 0..l.element_count as usize {
                if (**l.elements.add(i)).id == (*element).id {
                    *l.elements.add(i) = *l.elements.add(l.element_count as usize - 1);
                    l.element_count -= 1;
                    break;
                }
            }
        }
        let e = &mut *element;
        for i in 0..e.constraint_count as usize {
            let c = *e.constraints.add(i);
            expression_destroy(&mut (*c).lhs);
            expression_destroy(&mut (*c).rhs);
            free(c);
        }
        free(e.constraints);
        free(e.children);
        free(e.name.cast_mut());
        free(element);
    }
}

/// `constraint_element_add_child`. No duplicate or cycle check, like C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_add_child(
    parent: *mut ConstraintElement,
    child: *mut ConstraintElement,
) {
    if parent.is_null() || child.is_null() {
        // C asserts here.
        return;
    }
    // SAFETY: both valid.
    unsafe {
        let p = &mut *parent;
        if p.child_count >= p.child_capacity {
            p.child_capacity = p.child_capacity.wrapping_mul(2);
            p.children = grow(p.children, p.child_capacity as usize);
        }
        *p.children.add(p.child_count as usize) = child;
        p.child_count += 1;
        (*child).parent = parent;
    }
}

/// `constraint_element_remove_child`: swap-removes the first child with the
/// same id, and clears `child->parent` even when it was not found.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_remove_child(
    parent: *mut ConstraintElement,
    child: *mut ConstraintElement,
) {
    if parent.is_null() || child.is_null() {
        // C asserts here.
        return;
    }
    // SAFETY: both valid.
    unsafe {
        let p = &mut *parent;
        for i in 0..p.child_count as usize {
            if (**p.children.add(i)).id == (*child).id {
                *p.children.add(i) = *p.children.add(p.child_count as usize - 1);
                p.child_count -= 1;
                break;
            }
        }
        (*child).parent = ptr::null_mut();
    }
}

/// `constraint_element_set_bounds`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_set_bounds(
    element: *mut ConstraintElement,
    min_width: f32,
    min_height: f32,
    max_width: f32,
    max_height: f32,
) {
    // SAFETY: NULL (C asserts) or valid.
    if let Some(e) = unsafe { element.as_mut() } {
        e.min_width = min_width;
        e.min_height = min_height;
        e.max_width = max_width;
        e.max_height = max_height;
        e.is_dirty = true;
    }
}

/// `constraint_element_set_intrinsic_size`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_set_intrinsic_size(
    element: *mut ConstraintElement,
    width: f32,
    height: f32,
) {
    // SAFETY: NULL (C asserts) or valid.
    if let Some(e) = unsafe { element.as_mut() } {
        e.intrinsic_width = width;
        e.intrinsic_height = height;
        e.is_dirty = true;
    }
}

/// `constraint_element_set_margin`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_set_margin(
    element: *mut ConstraintElement,
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
) {
    // SAFETY: NULL (C asserts) or valid.
    if let Some(e) = unsafe { element.as_mut() } {
        e.margin_top = top;
        e.margin_right = right;
        e.margin_bottom = bottom;
        e.margin_left = left;
        e.is_dirty = true;
    }
}

/// `constraint_element_set_padding`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_set_padding(
    element: *mut ConstraintElement,
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
) {
    // SAFETY: NULL (C asserts) or valid.
    if let Some(e) = unsafe { element.as_mut() } {
        e.padding_top = top;
        e.padding_right = right;
        e.padding_bottom = bottom;
        e.padding_left = left;
        e.is_dirty = true;
    }
}

/// `constraint_element_set_visible`: marks `needs_layout` only on a change.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_set_visible(
    element: *mut ConstraintElement,
    visible: bool,
) {
    // SAFETY: NULL (C asserts) or valid.
    if let Some(e) = unsafe { element.as_mut() } {
        if e.is_visible != visible {
            e.is_visible = visible;
            e.needs_layout = true;
        }
    }
}

/* ----------------------------------------------------------- constraints */

/// `constraint_add_internal`: copies both expressions into a new constraint
/// appended to the layouter.
unsafe fn constraint_add_internal(
    l: &mut ConstraintLayouter,
    lhs: &ConstraintExpression,
    operator_: ConstraintOperator,
    rhs: &ConstraintExpression,
    strength: ConstraintStrength,
) -> *mut Constraint {
    // SAFETY (whole fn): the layouter's constraint array holds
    // `constraint_capacity` slots.
    unsafe {
        let c = alloc::<Constraint>(1);
        let id = next_id(&NEXT_CONSTRAINT_ID);
        c.write(Constraint {
            id,
            lhs: expression_copy(lhs),
            operator_,
            rhs: expression_copy(rhs),
            strength,
            is_active: true,
            internal_data: ptr::null_mut(),
        });
        if l.constraint_count >= l.constraint_capacity {
            l.constraint_capacity = l.constraint_capacity.wrapping_mul(2);
            l.constraints = grow(l.constraints, l.constraint_capacity as usize);
        }
        *l.constraints.add(l.constraint_count as usize) = c;
        l.constraint_count += 1;
        l.needs_rebuild = true;
        c
    }
}

/// Shared body of the three variable-to-variable helpers.
unsafe fn add_var_var(
    layouter: *mut ConstraintLayouter,
    element1: *mut ConstraintElement,
    var1: ConstraintVariableType,
    element2: *mut ConstraintElement,
    var2: ConstraintVariableType,
    operator_: ConstraintOperator,
    strength: ConstraintStrength,
) -> *mut Constraint {
    if layouter.is_null() || element1.is_null() || element2.is_null() {
        // C asserts here.
        return ptr::null_mut();
    }
    // SAFETY: all valid.
    unsafe {
        let l = &mut *layouter;
        let mut lhs = expression_create();
        let v1 = get_or_create_variable(l, var1, (*element1).id);
        expression_add_term(&mut lhs, v1, 1.0);
        let mut rhs = expression_create();
        let v2 = get_or_create_variable(l, var2, (*element2).id);
        expression_add_term(&mut rhs, v2, 1.0);
        let c = constraint_add_internal(l, &lhs, operator_, &rhs, strength);
        expression_destroy(&mut lhs);
        expression_destroy(&mut rhs);
        c
    }
}

/// Shared body of the three variable-to-constant helpers.
unsafe fn add_var_const(
    layouter: *mut ConstraintLayouter,
    element: *mut ConstraintElement,
    var: ConstraintVariableType,
    constant: f32,
    operator_: ConstraintOperator,
    strength: ConstraintStrength,
) -> *mut Constraint {
    if layouter.is_null() || element.is_null() {
        // C asserts here.
        return ptr::null_mut();
    }
    // SAFETY: all valid.
    unsafe {
        let l = &mut *layouter;
        let mut lhs = expression_create();
        let v = get_or_create_variable(l, var, (*element).id);
        expression_add_term(&mut lhs, v, 1.0);
        let mut rhs = expression_create();
        rhs.constant += constant;
        let c = constraint_add_internal(l, &lhs, operator_, &rhs, strength);
        expression_destroy(&mut lhs);
        expression_destroy(&mut rhs);
        c
    }
}

/// `constraint_add_equal`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_add_equal(
    layouter: *mut ConstraintLayouter,
    element1: *mut ConstraintElement,
    var1: ConstraintVariableType,
    element2: *mut ConstraintElement,
    var2: ConstraintVariableType,
    strength: ConstraintStrength,
) -> *mut Constraint {
    // SAFETY: forwarded caller contract.
    unsafe {
        add_var_var(
            layouter,
            element1,
            var1,
            element2,
            var2,
            CONSTRAINT_EQ,
            strength,
        )
    }
}

/// `constraint_add_less_than_or_equal`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_add_less_than_or_equal(
    layouter: *mut ConstraintLayouter,
    element1: *mut ConstraintElement,
    var1: ConstraintVariableType,
    element2: *mut ConstraintElement,
    var2: ConstraintVariableType,
    strength: ConstraintStrength,
) -> *mut Constraint {
    // SAFETY: forwarded caller contract.
    unsafe {
        add_var_var(
            layouter,
            element1,
            var1,
            element2,
            var2,
            CONSTRAINT_LE,
            strength,
        )
    }
}

/// `constraint_add_greater_than_or_equal`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_add_greater_than_or_equal(
    layouter: *mut ConstraintLayouter,
    element1: *mut ConstraintElement,
    var1: ConstraintVariableType,
    element2: *mut ConstraintElement,
    var2: ConstraintVariableType,
    strength: ConstraintStrength,
) -> *mut Constraint {
    // SAFETY: forwarded caller contract.
    unsafe {
        add_var_var(
            layouter,
            element1,
            var1,
            element2,
            var2,
            CONSTRAINT_GE,
            strength,
        )
    }
}

/// `constraint_add_constant_equal`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_add_constant_equal(
    layouter: *mut ConstraintLayouter,
    element: *mut ConstraintElement,
    var: ConstraintVariableType,
    constant: f32,
    strength: ConstraintStrength,
) -> *mut Constraint {
    // SAFETY: forwarded caller contract.
    unsafe { add_var_const(layouter, element, var, constant, CONSTRAINT_EQ, strength) }
}

/// `constraint_add_constant_less_than_or_equal`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_add_constant_less_than_or_equal(
    layouter: *mut ConstraintLayouter,
    element: *mut ConstraintElement,
    var: ConstraintVariableType,
    constant: f32,
    strength: ConstraintStrength,
) -> *mut Constraint {
    // SAFETY: forwarded caller contract.
    unsafe { add_var_const(layouter, element, var, constant, CONSTRAINT_LE, strength) }
}

/// `constraint_add_constant_greater_than_or_equal`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_add_constant_greater_than_or_equal(
    layouter: *mut ConstraintLayouter,
    element: *mut ConstraintElement,
    var: ConstraintVariableType,
    constant: f32,
    strength: ConstraintStrength,
) -> *mut Constraint {
    // SAFETY: forwarded caller contract.
    unsafe { add_var_const(layouter, element, var, constant, CONSTRAINT_GE, strength) }
}

/// `constraint_add_linear`: `sum(coefficients[i] * variables[i]) op constant`.
/// The variables are stored as given (not looked up in the layouter); terms
/// with the same variable id merge. A NULL entry in `variables` is skipped
/// (C dereferences it later and crashes).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_add_linear(
    layouter: *mut ConstraintLayouter,
    variables: *const *const ConstraintVariable,
    coefficients: *const f32,
    var_count: u32,
    operator_: ConstraintOperator,
    constant: f32,
    strength: ConstraintStrength,
) -> *mut Constraint {
    if layouter.is_null() || variables.is_null() || coefficients.is_null() {
        // C asserts here.
        return ptr::null_mut();
    }
    // SAFETY: arrays hold `var_count` entries.
    unsafe {
        let l = &mut *layouter;
        let mut lhs = expression_create();
        for i in 0..var_count as usize {
            let v = (*variables.add(i)).cast_mut();
            if v.is_null() {
                continue;
            }
            expression_add_term(&mut lhs, v, *coefficients.add(i));
        }
        let mut rhs = expression_create();
        rhs.constant += constant;
        let c = constraint_add_internal(l, &lhs, operator_, &rhs, strength);
        expression_destroy(&mut lhs);
        expression_destroy(&mut rhs);
        c
    }
}

/// `constraint_remove`: frees the layouter constraint with the same id
/// (swap-remove). Element-owned constraints are never found.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_remove(
    layouter: *mut ConstraintLayouter,
    constraint: *mut Constraint,
) {
    if layouter.is_null() || constraint.is_null() {
        // C asserts here.
        return;
    }
    // SAFETY: both valid; `constraint` is only read before any free.
    unsafe {
        let l = &mut *layouter;
        let id = (*constraint).id;
        for i in 0..l.constraint_count as usize {
            let c = *l.constraints.add(i);
            if (*c).id == id {
                expression_destroy(&mut (*c).lhs);
                expression_destroy(&mut (*c).rhs);
                free(c);
                *l.constraints.add(i) = *l.constraints.add(l.constraint_count as usize - 1);
                l.constraint_count -= 1;
                l.needs_rebuild = true;
                break;
            }
        }
    }
}

/* --------------------------------------------------------------- solving */

/// `constraint_layout_solve`: every call adds four REQUIRED constraints
/// (x = 0, y = 0, width, height) for each visible root element, so they
/// accumulate across calls and the first ones keep winning; then solves,
/// optionally prints statistics, and bumps the generation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layout_solve(
    layouter: *mut ConstraintLayouter,
    available_width: f32,
    available_height: f32,
) -> bool {
    if layouter.is_null() {
        // C asserts here.
        return false;
    }
    // SAFETY: `layouter` is valid; the element list is only read by index
    // while constraints (not elements) are appended.
    unsafe {
        let mut i = 0usize;
        while i < (*layouter).element_count as usize {
            let e = *(*layouter).elements.add(i);
            if (*e).parent.is_null() && (*e).is_visible {
                let s = CONSTRAINT_STRENGTH_REQUIRED;
                constraint_add_constant_equal(layouter, e, VAR_X, 0.0, s);
                constraint_add_constant_equal(layouter, e, VAR_Y, 0.0, s);
                constraint_add_constant_equal(layouter, e, VAR_WIDTH, available_width, s);
                constraint_add_constant_equal(layouter, e, VAR_HEIGHT, available_height, s);
            }
            i += 1;
        }
        let l = &mut *layouter;
        let result = solve_constraints(l);
        if l.enable_debug {
            libc::printf(
                c"[Constraint Solver] Iterations: %u, Converged: %s\n".as_ptr(),
                l.iteration_count,
                if result { c"yes" } else { c"no" }.as_ptr(),
            );
        }
        l.current_generation = l.current_generation.wrapping_add(1);
        result
    }
}

/// `constraint_element_get_layout`: reads the element's embedded variable
/// copies (which the solver does not update, so this is 0 unless a caller
/// wrote them).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_get_layout(
    element: *const ConstraintElement,
    out_x: *mut f32,
    out_y: *mut f32,
    out_width: *mut f32,
    out_height: *mut f32,
) {
    if element.is_null()
        || out_x.is_null()
        || out_y.is_null()
        || out_width.is_null()
        || out_height.is_null()
    {
        // C asserts here.
        return;
    }
    // SAFETY: all valid.
    unsafe {
        *out_x = (*element).var_x.current_value;
        *out_y = (*element).var_y.current_value;
        *out_width = (*element).var_width.current_value;
        *out_height = (*element).var_height.current_value;
    }
}

/* --------------------------------------------------- invalidation, cache */

/// `constraint_element_invalidate`: marks the element and, recursively, its
/// children.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_invalidate(element: *mut ConstraintElement) {
    if element.is_null() {
        // C asserts here.
        return;
    }
    // SAFETY: valid element with `child_count` valid children.
    unsafe {
        let e = &mut *element;
        e.is_dirty = true;
        e.needs_layout = true;
        e.generation = e.generation.wrapping_add(1);
        for i in 0..e.child_count as usize {
            constraint_element_invalidate(*e.children.add(i));
        }
    }
}

/// `constraint_layouter_invalidate_all`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_invalidate_all(layouter: *mut ConstraintLayouter) {
    if layouter.is_null() {
        // C asserts here.
        return;
    }
    // SAFETY: valid layouter.
    unsafe {
        let l = &mut *layouter;
        for i in 0..l.element_count as usize {
            constraint_element_invalidate(*l.elements.add(i));
        }
        l.current_generation = l.current_generation.wrapping_add(1);
    }
}

/// `constraint_layout_is_cached`. Nothing ever fills the cache, so this is
/// false unless a caller wrote entries.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layout_is_cached(
    layouter: *const ConstraintLayouter,
    element: *const ConstraintElement,
) -> bool {
    if layouter.is_null() || element.is_null() {
        // C asserts here.
        return false;
    }
    // SAFETY: both valid.
    unsafe {
        let cache = (*layouter).layout_cache;
        if cache.is_null() {
            return false;
        }
        for i in 0..(*cache).entry_count as usize {
            let entry = &*(*cache).entries.add(i);
            if entry.element_id == (*element).id
                && entry.generation == (*element).generation
                && entry.is_valid
            {
                return true;
            }
        }
        false
    }
}

/// `constraint_layout_cache_clear`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layout_cache_clear(layouter: *mut ConstraintLayouter) {
    // SAFETY: NULL or valid.
    unsafe {
        if layouter.is_null() || (*layouter).layout_cache.is_null() {
            // C asserts here.
            return;
        }
        (*(*layouter).layout_cache).entry_count = 0;
    }
}

/* ------------------------------------------------------- stats and debug */

/// `constraint_layouter_get_stats`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_get_stats(
    layouter: *const ConstraintLayouter,
    out_iterations: *mut u32,
    out_time_ms: *mut f32,
) {
    if layouter.is_null() || out_iterations.is_null() || out_time_ms.is_null() {
        // C asserts here.
        return;
    }
    // SAFETY: all valid.
    unsafe {
        *out_iterations = (*layouter).iteration_count;
        *out_time_ms = (*layouter).solve_time_ms;
    }
}

/// `constraint_layouter_get_constraint_count` (0 for NULL).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_get_constraint_count(
    layouter: *const ConstraintLayouter,
) -> u32 {
    // SAFETY: NULL or valid.
    unsafe { layouter.as_ref() }.map_or(0, |l| l.constraint_count)
}

/// `constraint_layouter_get_variable_count` (0 for NULL).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_get_variable_count(
    layouter: *const ConstraintLayouter,
) -> u32 {
    // SAFETY: NULL or valid.
    unsafe { layouter.as_ref() }.map_or(0, |l| l.variable_count)
}

/// `constraint_layouter_get_element_count` (0 for NULL).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_get_element_count(
    layouter: *const ConstraintLayouter,
) -> u32 {
    // SAFETY: NULL or valid.
    unsafe { layouter.as_ref() }.map_or(0, |l| l.element_count)
}

/// `constraint_layouter_print_state`: prints through C `printf`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_layouter_print_state(layouter: *const ConstraintLayouter) {
    // SAFETY: NULL or valid; format strings match their arguments.
    unsafe {
        let Some(l) = layouter.as_ref() else {
            return;
        };
        libc::printf(c"=== Constraint Layouter State ===\n".as_ptr());
        libc::printf(c"Elements: %u\n".as_ptr(), l.element_count);
        libc::printf(c"Variables: %u\n".as_ptr(), l.variable_count);
        libc::printf(c"Constraints: %u\n".as_ptr(), l.constraint_count);
        libc::printf(c"Iterations: %u\n".as_ptr(), l.iteration_count);
        libc::printf(c"Generation: %u\n".as_ptr(), l.current_generation);
        let entries = l.layout_cache.as_ref().map_or(0, |c| c.entry_count);
        libc::printf(c"Cache entries: %u\n".as_ptr(), entries);
    }
}

/// `constraint_element_print_layout`: prints through C `printf`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn constraint_element_print_layout(element: *const ConstraintElement) {
    // SAFETY: NULL or valid; format strings match their arguments.
    unsafe {
        let Some(e) = element.as_ref() else {
            return;
        };
        let name = if e.name.is_null() {
            c"unnamed".as_ptr()
        } else {
            e.name
        };
        libc::printf(c"=== Element: %s (ID: %u) ===\n".as_ptr(), name, e.id);
        libc::printf(
            c"Position: (%.2f, %.2f)\n".as_ptr(),
            f64::from(e.var_x.current_value),
            f64::from(e.var_y.current_value),
        );
        libc::printf(
            c"Size: %.2f x %.2f\n".as_ptr(),
            f64::from(e.var_width.current_value),
            f64::from(e.var_height.current_value),
        );
        libc::printf(
            c"Bounds: [%.2f-%.2f, %.2f-%.2f]\n".as_ptr(),
            f64::from(e.min_width),
            f64::from(e.max_width),
            f64::from(e.min_height),
            f64::from(e.max_height),
        );
        libc::printf(
            c"Visible: %s\n".as_ptr(),
            if e.is_visible { c"yes" } else { c"no" }.as_ptr(),
        );
        libc::printf(
            c"Dirty: %s\n".as_ptr(),
            if e.is_dirty { c"yes" } else { c"no" }.as_ptr(),
        );
    }
}
