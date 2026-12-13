//! The food tooltip (`src/engine/gameplay/food_ui.c`), ported to Rust.
//!
//! It builds a panel and four labels through the `UIManager` callbacks, from
//! the item that [`food_get_item`] returns. `UIManager`, `UIElementDesc`,
//! `Vec2` and `Vec4` follow the C layouts (`ui/ui_manager.h`,
//! `core/math/types.h`); `Vec2` and `Vec4` keep their SIMD member so they are
//! passed by value exactly as C passes them. Numbers are formatted by the C
//! library's `snprintf`, as in C, so the label text is byte-identical.

use core::ffi::{c_char, c_int, c_void};
use core::ptr;

use crate::food::{FoodItem, MAX_NUTRIENTS, food_get_item};

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// C `vec2`: `union ALIGN(16) { struct { f32 x, y; }; f32 e[2]; simd_vec_t simd; }`.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union CVec2 {
    /// `e[2]`: x, y.
    pub e: [f32; 2],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

impl CVec2 {
    /// A vector with the two unused lanes zeroed.
    pub const fn new(x: f32, y: f32) -> Self {
        let mut v = Self::zero();
        v.e = [x, y];
        v
    }

    const fn zero() -> Self {
        // SAFETY: every member is plain floats, so all-zero bytes are valid.
        unsafe { core::mem::zeroed() }
    }

    fn x(self) -> f32 {
        // SAFETY: `e` overlays the first two lanes of every member.
        unsafe { self.e[0] }
    }

    fn y(self) -> f32 {
        // SAFETY: as above.
        unsafe { self.e[1] }
    }
}

/// C `vec4`: `union ALIGN(16) { struct { f32 x, y, z, w; }; f32 e[4]; simd_vec_t simd; }`.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union CVec4 {
    /// `e[4]`.
    pub e: [f32; 4],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

impl CVec4 {
    const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { e: [x, y, z, w] }
    }
}

/// `UI_ELEMENT_LABEL` (`UIElementType`).
pub const UI_ELEMENT_LABEL: c_int = 1;
/// `UI_ELEMENT_PANEL`.
pub const UI_ELEMENT_PANEL: c_int = 4;

/// `UIElementDesc` (`ui/ui_manager.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UIElementDesc {
    /// `UIElementType`.
    pub r#type: c_int,
    /// Element id.
    pub id: *const c_char,
    /// Position.
    pub position: CVec2,
    /// Size.
    pub size: CVec2,
    /// Text colour.
    pub color: CVec4,
    /// Background colour.
    pub background_color: CVec4,
    /// Text, or null.
    pub text: *const c_char,
    /// `UIFont *`.
    pub font: *mut c_void,
    /// Font size.
    pub font_size: f32,
    /// Visible.
    pub visible: bool,
    /// Enabled.
    pub enabled: bool,
    /// Interactive.
    pub interactive: bool,
    /// User data.
    pub user_data: *mut c_void,
}

impl UIElementDesc {
    fn zeroed() -> Self {
        // SAFETY: null pointers, zero floats and false are all valid here.
        unsafe { core::mem::zeroed() }
    }
}

/// `UIManager::create_element`.
pub type CreateElementFn =
    unsafe extern "C" fn(ui: *mut UIManager, desc: *const UIElementDesc) -> *mut c_void;
/// `UIManager::destroy_element`.
pub type DestroyElementFn = unsafe extern "C" fn(ui: *mut UIManager, element: *mut c_void);

/// The start of `UIManager` (`ui/ui_manager.h`), up to the two callbacks this
/// module uses. It is only ever reached through a pointer the caller owns,
/// so the fields after `destroy_element` need not be declared.
#[repr(C)]
pub struct UIManager {
    /// `init`, `shutdown`, `update`, `render`: not used here.
    pub lifecycle: [*const c_void; 4],
    /// `create_element`.
    pub create_element: Option<CreateElementFn>,
    /// `destroy_element`.
    pub destroy_element: Option<DestroyElementFn>,
}

/// `food_ui_context_t` (`gameplay/food_ui.h`).
#[repr(C)]
pub struct FoodUiContext {
    /// The UI the elements belong to.
    pub ui_manager: *mut UIManager,
    /// The tooltip panel.
    pub tooltip_panel: *mut c_void,
    /// The item name.
    pub name_label: *mut c_void,
    /// The item description.
    pub description_label: *mut c_void,
    /// Restore amounts.
    pub stats_label: *mut c_void,
    /// One line per nutrient.
    pub nutrients_label: *mut c_void,
    /// Whether the tooltip is shown.
    pub is_visible: bool,
}

#[cfg_attr(
    all(windows, target_env = "msvc"),
    link(name = "legacy_stdio_definitions")
)]
unsafe extern "C" {
    fn snprintf(buffer: *mut c_char, size: usize, format: *const c_char, ...) -> c_int;
}

/// `ui->create_element(ui, desc)`. A null callback creates nothing (C would
/// crash).
unsafe fn create(ui: *mut UIManager, desc: &UIElementDesc) -> *mut c_void {
    // SAFETY: `ui` is the live manager, per the caller.
    match unsafe { (*ui).create_element } {
        Some(f) => unsafe { f(ui, desc) },
        None => ptr::null_mut(),
    }
}

/// `ui->destroy_element(ui, element)`, skipped for a null element as in C.
unsafe fn destroy(ui: *mut UIManager, element: *mut c_void) {
    if element.is_null() {
        return;
    }
    // SAFETY: `ui` is the live manager, per the caller.
    if let Some(f) = unsafe { (*ui).destroy_element } {
        unsafe { f(ui, element) };
    }
}

/// Destroys the five elements in the C order.
unsafe fn destroy_all(ctx: &FoodUiContext) {
    let ui = ctx.ui_manager;
    for element in [
        ctx.tooltip_panel,
        ctx.name_label,
        ctx.description_label,
        ctx.stats_label,
        ctx.nutrients_label,
    ] {
        unsafe { destroy(ui, element) };
    }
}

/// The static `create_label` helper.
unsafe fn create_label(
    ui: *mut UIManager,
    id: &'static core::ffi::CStr,
    position: CVec2,
    size: CVec2,
    text: *const c_char,
    color: CVec4,
    font_size: f32,
) -> *mut c_void {
    let mut desc = UIElementDesc::zeroed();
    desc.r#type = UI_ELEMENT_LABEL;
    desc.id = id.as_ptr();
    desc.position = position;
    desc.size = size;
    desc.text = text;
    desc.color = color;
    desc.font_size = font_size;
    desc.visible = true;
    desc.enabled = true;
    unsafe { create(ui, &desc) }
}

/// `food_ui_create`: a zeroed context for `ui_manager`, or null.
#[unsafe(no_mangle)]
pub extern "C" fn food_ui_create(ui_manager: *mut UIManager) -> *mut FoodUiContext {
    if ui_manager.is_null() {
        return ptr::null_mut();
    }
    // calloc, so food_ui_destroy can free() it as the C version does.
    let ctx = unsafe { libc::calloc(1, size_of::<FoodUiContext>()) }.cast::<FoodUiContext>();
    if ctx.is_null() {
        return ptr::null_mut();
    }
    unsafe { (*ctx).ui_manager = ui_manager };
    ctx
}

/// `food_ui_destroy`: destroys the elements and frees the context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn food_ui_destroy(context: *mut FoodUiContext) {
    if context.is_null() {
        return;
    }
    let ctx = unsafe { &*context };
    if !ctx.ui_manager.is_null() {
        unsafe { destroy_all(ctx) };
    }
    unsafe { libc::free(context.cast()) };
}

/// The nutrient label used for `nutrient_type_t`.
fn nutrient_name(kind: u32) -> &'static core::ffi::CStr {
    match kind {
        0 => c"Protein",
        1 => c"Carbs",
        2 => c"Fat",
        3 => c"Vitamins",
        4 => c"Minerals",
        5 => c"Water",
        6 => c"Fiber",
        7 => c"Antiox",
        _ => c"Unknown",
    }
}

/// Appends the NUL-terminated `text` to the NUL-terminated `buffer`, as
/// `strcat` does (the caller keeps it within the buffer).
fn append(buffer: &mut [u8], text: &[u8]) {
    let start = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    let n = text.len().min(buffer.len().saturating_sub(start + 1));
    buffer[start..start + n].copy_from_slice(&text[..n]);
    buffer[start + n] = 0;
}

/// `food_ui_show_tooltip`: replaces the tooltip with one for `food_id`, or
/// hides it when the item does not exist.
// `CVec2` carries `__m128` / `float32x4_t`, which the lint calls FFI-unsafe,
// but it mirrors the C union exactly; that is what fixes the calling convention.
#[allow(improper_ctypes_definitions)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn food_ui_show_tooltip(
    context: *mut FoodUiContext,
    food_id: u32,
    position: CVec2,
) {
    if context.is_null() || unsafe { (*context).ui_manager.is_null() } {
        return;
    }
    let item_ptr = food_get_item(food_id);
    if item_ptr.is_null() {
        unsafe { food_ui_hide_tooltip(context) };
        return;
    }
    // SAFETY: the food table entry stays valid while no item is added.
    let item: &FoodItem = unsafe { &*item_ptr };
    let ctx = unsafe { &mut *context };
    let ui = ctx.ui_manager;

    // Cleanup old elements (the pointers are left as they are, as in C).
    unsafe { destroy_all(ctx) };

    let mut stats = [0u8; 256];
    unsafe {
        snprintf(
            stats.as_mut_ptr().cast(),
            stats.len(),
            c"Health: +%.1f  Stamina: +%.1f\nHunger: -%.1f  Thirst: -%.1f".as_ptr(),
            f64::from(item.health_restore),
            f64::from(item.stamina_restore),
            f64::from(item.hunger_reduction),
            f64::from(item.thirst_reduction),
        )
    };

    let mut nutrients = [0u8; 1024];
    append(&mut nutrients, b"Nutrients:\n");
    // C reads nutrients[i] for every i below nutrient_count; the table never
    // holds more than MAX_NUTRIENTS, and the bound keeps the read in range.
    let count = (item.nutrient_count as usize).min(MAX_NUTRIENTS);
    for n in &item.nutrients[..count] {
        let mut line = [0u8; 128];
        unsafe {
            snprintf(
                line.as_mut_ptr().cast(),
                line.len(),
                c"- %s: %.1f\n".as_ptr(),
                nutrient_name(n.r#type).as_ptr(),
                f64::from(n.amount),
            )
        };
        let len = line.iter().position(|&b| b == 0).unwrap_or(line.len());
        append(&mut nutrients, &line[..len]);
    }

    // Layout
    let width = 250.0f32;
    let padding = 10.0f32;
    let mut current_y = position.y() + padding;
    let x = position.x() + padding;

    // Estimate height (the nutrient term is u32 arithmetic in C).
    let mut height = padding * 2.0;
    height += 25.0;
    height += 40.0;
    height += 40.0;
    height += 20u32.wrapping_mul(item.nutrient_count.wrapping_add(1)) as f32;

    let mut panel = UIElementDesc::zeroed();
    panel.r#type = UI_ELEMENT_PANEL;
    panel.id = c"food_tooltip_panel".as_ptr();
    panel.position = position;
    panel.size = CVec2::new(width, height);
    panel.background_color = CVec4::new(0.1, 0.1, 0.1, 0.95);
    panel.visible = true;
    panel.enabled = false;
    ctx.tooltip_panel = unsafe { create(ui, &panel) };

    ctx.name_label = unsafe {
        create_label(
            ui,
            c"food_tooltip_name",
            CVec2::new(x, current_y),
            CVec2::new(width - 20.0, 25.0),
            item.name.as_ptr(),
            CVec4::new(1.0, 1.0, 1.0, 1.0),
            20.0,
        )
    };
    current_y += 30.0;

    ctx.description_label = unsafe {
        create_label(
            ui,
            c"food_tooltip_desc",
            CVec2::new(x, current_y),
            CVec2::new(width - 20.0, 40.0),
            item.description.as_ptr(),
            CVec4::new(0.8, 0.8, 0.8, 1.0),
            14.0,
        )
    };
    current_y += 45.0;

    ctx.stats_label = unsafe {
        create_label(
            ui,
            c"food_tooltip_stats",
            CVec2::new(x, current_y),
            CVec2::new(width - 20.0, 40.0),
            stats.as_ptr().cast(),
            CVec4::new(0.7, 1.0, 0.7, 1.0),
            14.0,
        )
    };
    current_y += 45.0;

    // C: 20.0f * (item->nutrient_count + 1), the sum converted to float.
    let nutrients_height = 20.0f32 * item.nutrient_count.wrapping_add(1) as f32;
    ctx.nutrients_label = unsafe {
        create_label(
            ui,
            c"food_tooltip_nutr",
            CVec2::new(x, current_y),
            CVec2::new(width - 20.0, nutrients_height),
            nutrients.as_ptr().cast(),
            CVec4::new(0.7, 0.7, 1.0, 1.0),
            14.0,
        )
    };

    ctx.is_visible = true;
}

/// `food_ui_hide_tooltip`: destroys the elements of a visible tooltip.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn food_ui_hide_tooltip(context: *mut FoodUiContext) {
    if context.is_null() {
        return;
    }
    let ctx = unsafe { &mut *context };
    if ctx.ui_manager.is_null() || !ctx.is_visible {
        return;
    }
    unsafe { destroy_all(ctx) };
    ctx.tooltip_panel = ptr::null_mut();
    ctx.name_label = ptr::null_mut();
    ctx.description_label = ptr::null_mut();
    ctx.stats_label = ptr::null_mut();
    ctx.nutrients_label = ptr::null_mut();
    ctx.is_visible = false;
}

// Layout must match ui/ui_manager.h, gameplay/food_ui.h and core/math/types.h
// (the parity test pins the C side with _Static_assert).
const _: () = {
    assert!(size_of::<CVec2>() == 16 && align_of::<CVec2>() == 16);
    assert!(size_of::<CVec4>() == 16 && align_of::<CVec4>() == 16);
    assert!(size_of::<UIElementDesc>() == 112 && align_of::<UIElementDesc>() == 16);
    assert!(core::mem::offset_of!(UIElementDesc, position) == 16);
    assert!(core::mem::offset_of!(UIElementDesc, text) == 80);
    assert!(core::mem::offset_of!(UIElementDesc, font_size) == 96);
    assert!(core::mem::offset_of!(UIElementDesc, user_data) == 104);
    assert!(core::mem::offset_of!(UIManager, create_element) == 32);
    assert!(size_of::<FoodUiContext>() == 56);
};
