//! `#[repr(C)]` copies of the C types the combo box reads and writes:
//! `Widget`, `UIEvent` and `UIEventHandler` (`src/engine/ui/widgets/widget.h`),
//! `ComboBoxData` (`combobox.h`) and the math unions `Vec2` / `Vec4`
//! (`src/engine/include/core/math/types.h`). The `const` checks at the bottom
//! pin size and field offsets; `tests/parity/combobox_parity_test.c` checks the
//! same numbers on the C side with `_Static_assert`.

use core::ffi::{c_char, c_int, c_void};
use core::mem::offset_of;

#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::float32x4_t as SimdVec;
#[cfg(target_arch = "x86")]
use core::arch::x86::__m128 as SimdVec;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::__m128 as SimdVec;

/// C `vec2` / `Vec2` / `Size`:
/// `union ALIGN(16) { struct { f32 x, y; }; f32 e[2]; simd_vec_t simd; }`.
/// Sixteen bytes; the SIMD member is copied so that passing it by value uses
/// the same registers as C (on AArch64 it is not a float aggregate).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union Vec2 {
    /// `e[2]`: `x`, `y`.
    pub e: [f32; 2],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

impl Vec2 {
    /// A vector with the given lanes and the upper eight bytes zeroed.
    pub fn new(x: f32, y: f32) -> Self {
        // SAFETY: every member is plain floats; all-zero bytes are valid.
        let mut v: Self = unsafe { core::mem::zeroed() };
        v.e = [x, y];
        v
    }

    /// `x`.
    pub fn x(self) -> f32 {
        // SAFETY: `e` covers the first eight bytes, which are always floats.
        unsafe { self.e[0] }
    }

    /// `y`.
    pub fn y(self) -> f32 {
        // SAFETY: as in `x`.
        unsafe { self.e[1] }
    }
}

/// C `vec4` / `Vec4`:
/// `union ALIGN(16) { struct { f32 x, y, z, w; }; f32 e[4]; simd_vec_t simd; }`.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub union Vec4 {
    /// `e[4]`: `x`, `y`, `z`, `w`.
    pub e: [f32; 4],
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64"))]
    #[allow(
        dead_code,
        reason = "present only so the C calling convention matches; never read"
    )]
    simd: SimdVec,
}

impl Vec4 {
    /// A vector with the given lanes.
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { e: [x, y, z, w] }
    }
}

/// C `BoxEdges`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxEdges {
    /// `top`.
    pub top: f32,
    /// `right`.
    pub right: f32,
    /// `bottom`.
    pub bottom: f32,
    /// `left`.
    pub left: f32,
}

/// C `void (*destroy)(Widget*)` and `void (*render)(Widget*)`.
pub type WidgetFn = Option<unsafe extern "C" fn(widget: *mut Widget)>;
/// C `void (*layout)(Widget*, float, float)`.
pub type WidgetLayoutFn =
    Option<unsafe extern "C" fn(widget: *mut Widget, available_width: f32, available_height: f32)>;
/// C `Size (*measure)(Widget*, float, float)`.
pub type WidgetMeasureFn = Option<
    unsafe extern "C" fn(widget: *mut Widget, available_width: f32, available_height: f32) -> Vec2,
>;
/// C `bool (*handle_event)(Widget*, UIEvent*)`.
pub type WidgetEventFn =
    Option<unsafe extern "C" fn(widget: *mut Widget, event: *mut UIEvent) -> bool>;

/// C `struct Widget`, field for field.
#[repr(C)]
pub struct Widget {
    /// `id`.
    pub id: u32,
    /// `name` (heap, `strdup`).
    pub name: *mut c_char,
    /// `text`.
    pub text: *mut c_char,
    /// `parent`.
    pub parent: *mut Widget,
    /// `children` (heap, `memory_alloc`).
    pub children: *mut *mut Widget,
    /// `child_count`.
    pub child_count: u32,
    /// `child_capacity`.
    pub child_capacity: u32,
    /// `position`.
    pub position: Vec2,
    /// `size`.
    pub size: Vec2,
    /// `min_size`.
    pub min_size: Vec2,
    /// `max_size`.
    pub max_size: Vec2,
    /// `preferred_size`.
    pub preferred_size: Vec2,
    /// `background_color`.
    pub background_color: Vec4,
    /// `border_color`.
    pub border_color: Vec4,
    /// `text_color`.
    pub text_color: Vec4,
    /// `border_width`.
    pub border_width: f32,
    /// `corner_radius`.
    pub corner_radius: f32,
    /// `opacity`.
    pub opacity: f32,
    /// `state` (`WidgetState`).
    pub state: u32,
    /// `visible`.
    pub visible: bool,
    /// `enabled`.
    pub enabled: bool,
    /// `focused`.
    pub focused: bool,
    /// `hoverable`.
    pub hoverable: bool,
    /// `focusable`.
    pub focusable: bool,
    /// `draggable`.
    pub draggable: bool,
    /// `margin`.
    pub margin: BoxEdges,
    /// `padding`.
    pub padding: BoxEdges,
    /// `border`.
    pub border: BoxEdges,
    /// `event_handlers`: a singly linked list owned by `widget.c`.
    pub event_handlers: *mut UIEventHandler,
    /// `handler_count`.
    pub handler_count: u32,
    /// `focus_navigation` (`UIFocusNavigation`).
    pub focus_navigation: u32,
    /// `focus_prev`.
    pub focus_prev: *mut Widget,
    /// `focus_next`.
    pub focus_next: *mut Widget,
    /// `tooltip_text`.
    pub tooltip_text: *mut c_char,
    /// `user_data`.
    pub user_data: *mut c_void,
    /// `dirty`.
    pub dirty: bool,
    /// `needs_layout`.
    pub needs_layout: bool,
    /// `needs_redraw`.
    pub needs_redraw: bool,
    /// `z_index`.
    pub z_index: u32,
    /// `destroy`.
    pub destroy: WidgetFn,
    /// `render`.
    pub render: WidgetFn,
    /// `layout`.
    pub layout: WidgetLayoutFn,
    /// `measure`.
    pub measure: WidgetMeasureFn,
    /// `handle_event`.
    pub handle_event: WidgetEventFn,
}

/// The `mouse` member of the `UIEvent` union.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UIMouseEvent {
    /// `position`.
    pub position: Vec2,
    /// `global_position`.
    pub global_position: Vec2,
    /// `button` (`UIMouseButton`).
    pub button: u32,
    /// `wheel_delta`.
    pub wheel_delta: f32,
    /// `click_count`.
    pub click_count: i32,
}

/// The `keyboard` member of the `UIEvent` union.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UIKeyboardEvent {
    /// `key_code`.
    pub key_code: u32,
    /// `scan_code`.
    pub scan_code: u32,
    /// `repeat`.
    pub repeat: bool,
    /// `character`.
    pub character: c_char,
}

/// The anonymous union in `UIEvent`. Only the members the widgets read are
/// named; `_size` gives it the C size (48 bytes, the `mouse`/`touch`/`drag`
/// members) and alignment.
#[repr(C)]
#[derive(Clone, Copy)]
pub union UIEventData {
    /// `mouse`.
    pub mouse: UIMouseEvent,
    /// `keyboard`.
    pub keyboard: UIKeyboardEvent,
    _size: [Vec2; 3],
}

/// C `struct UIEvent`.
#[repr(C)]
pub struct UIEvent {
    /// `type` (`UIEventType`).
    pub r#type: u32,
    /// `timestamp`.
    pub timestamp: u64,
    /// `modifiers` (`UIModifiers`).
    pub modifiers: u32,
    /// The anonymous union.
    pub data: UIEventData,
    /// `handled`.
    pub handled: bool,
    /// `prevent_default`.
    pub prevent_default: bool,
    /// `stop_propagation`.
    pub stop_propagation: bool,
}

/// C `UIEventCallback`: `bool (*)(Widget*, UIEvent*, void* user_data)`.
pub type UIEventCallback = Option<
    unsafe extern "C" fn(widget: *mut Widget, event: *mut UIEvent, user_data: *mut c_void) -> bool,
>;

/// C `struct UIEventHandler`: one node of a widget's handler list.
#[repr(C)]
pub struct UIEventHandler {
    /// `event_type` (`UIEventType`).
    pub event_type: u32,
    /// `callback`.
    pub callback: UIEventCallback,
    /// `user_data`.
    pub user_data: *mut c_void,
    /// `active`.
    pub active: bool,
    /// `next`.
    pub next: *mut UIEventHandler,
}

/// C `ComboBoxSelectCallback`.
pub type ComboBoxSelectCallback = Option<
    unsafe extern "C" fn(
        combobox: *mut Widget,
        index: c_int,
        text: *const c_char,
        user_data: *mut c_void,
    ),
>;

/// C `struct ComboBoxData`, the combo box state behind `Widget::user_data`.
#[repr(C)]
pub struct ComboBoxData {
    /// `items`: `item_capacity` slots (`memory_alloc`), the first
    /// `item_count` holding `strdup` copies.
    pub items: *mut *mut c_char,
    /// `item_count`.
    pub item_count: u32,
    /// `item_capacity`.
    pub item_capacity: u32,
    /// `selected_index` (-1 for none).
    pub selected_index: c_int,
    /// `is_open`.
    pub is_open: bool,
    /// `max_dropdown_height`.
    pub max_dropdown_height: f32,
    /// `label_widget` (a child of the combo box).
    pub label_widget: *mut Widget,
    /// `button_widget` (a child of the combo box).
    pub button_widget: *mut Widget,
    /// `list_container` (a child of the combo box).
    pub list_container: *mut Widget,
    /// `on_select`.
    pub on_select: ComboBoxSelectCallback,
    /// `callback_user_data`.
    pub callback_user_data: *mut c_void,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Vec2>() == 16 && align_of::<Vec2>() == 16);
    assert!(size_of::<Vec4>() == 16 && align_of::<Vec4>() == 16);
    assert!(size_of::<Widget>() == 352);
    assert!(offset_of!(Widget, parent) == 24);
    assert!(offset_of!(Widget, children) == 32);
    assert!(offset_of!(Widget, child_count) == 40);
    assert!(offset_of!(Widget, position) == 48);
    assert!(offset_of!(Widget, size) == 64);
    assert!(offset_of!(Widget, background_color) == 128);
    assert!(offset_of!(Widget, text_color) == 160);
    assert!(offset_of!(Widget, border_width) == 176);
    assert!(offset_of!(Widget, state) == 188);
    assert!(offset_of!(Widget, visible) == 192);
    assert!(offset_of!(Widget, hoverable) == 195);
    assert!(offset_of!(Widget, margin) == 200);
    assert!(offset_of!(Widget, event_handlers) == 248);
    assert!(offset_of!(Widget, user_data) == 288);
    assert!(offset_of!(Widget, dirty) == 296);
    assert!(offset_of!(Widget, z_index) == 300);
    assert!(offset_of!(Widget, destroy) == 304);
    assert!(offset_of!(Widget, handle_event) == 336);
    assert!(size_of::<UIEvent>() == 96);
    assert!(offset_of!(UIEvent, data) == 32);
    assert!(offset_of!(UIEvent, handled) == 80);
    assert!(offset_of!(UIEvent, stop_propagation) == 82);
    assert!(size_of::<UIEventHandler>() == 40);
    assert!(offset_of!(UIEventHandler, callback) == 8);
    assert!(offset_of!(UIEventHandler, user_data) == 16);
    assert!(offset_of!(UIEventHandler, active) == 24);
    assert!(offset_of!(UIEventHandler, next) == 32);
    assert!(size_of::<ComboBoxData>() == 72);
    assert!(offset_of!(ComboBoxData, item_count) == 8);
    assert!(offset_of!(ComboBoxData, item_capacity) == 12);
    assert!(offset_of!(ComboBoxData, selected_index) == 16);
    assert!(offset_of!(ComboBoxData, is_open) == 20);
    assert!(offset_of!(ComboBoxData, max_dropdown_height) == 24);
    assert!(offset_of!(ComboBoxData, label_widget) == 32);
    assert!(offset_of!(ComboBoxData, button_widget) == 40);
    assert!(offset_of!(ComboBoxData, list_container) == 48);
    assert!(offset_of!(ComboBoxData, on_select) == 56);
    assert!(offset_of!(ComboBoxData, callback_user_data) == 64);
};
