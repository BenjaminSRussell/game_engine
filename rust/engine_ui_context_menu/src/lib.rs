//! The context menu widget from `src/engine/ui/widgets/context_menu.c`, ported
//! to Rust. Every export keeps its C name and ABI (`context_menu.h`). The
//! widget base (`widget.c`), the button widget used for the items
//! (`ui_button.c`), the unified allocator and logger stay in C and are called
//! through [`c`]; the private render, layout, measure and destroy functions
//! are installed in the widget's function table exactly as in C, and the item
//! click handler is handed to `ui_button_set_on_click` as in C.
//!
//! Deliberate differences from the C code (all where C reads uninitialised
//! memory or dereferences NULL):
//! - `ui_context_menu_create` sets `on_select` and `user_data` to NULL. C
//!   leaves them as whatever `memory_alloc` returned (it does not zero), so
//!   clicking an item before `ui_context_menu_set_callback` called a garbage
//!   pointer. `hover_color` is still left unset, as in C (nothing reads it).
//! - `ui_context_menu_add_item`: when the item data allocation fails, C writes
//!   through NULL. The port still adds the button, with NULL data, so clicking
//!   it does nothing (the click handler ignores NULL data, as in C).
//! - `ui_context_menu_add_separator`: when `widget_create` fails, C writes
//!   through NULL. The port returns without adding anything.
//!
//! Every other behaviour matches C, including the quirks: render draws
//! nothing; destroy frees each child's `user_data` (the item data) but not the
//! child widgets themselves, and leaves the buttons' own `user_data` pointing
//! at the freed data; `text` and `tooltip_text` are not freed.

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]
#![allow(
    improper_ctypes,
    improper_ctypes_definitions,
    reason = "Vec2 and Vec4 carry a float32x4_t / __m128 member, which rustc calls \
              FFI-unsafe, but they mirror the C unions exactly; that is what fixes \
              the calling convention"
)]

mod c;
#[cfg(test)]
mod tests;
mod types;

pub use types::{
    BoxEdges, ButtonCallback, ContextMenuCallback, MenuItemData, UIButton, UIContextMenu, UIEvent,
    UIEventData, UIKeyboardEvent, UIMouseEvent, Vec2, Vec4, Widget, WidgetEventFn, WidgetFn,
    WidgetLayoutFn, WidgetMeasureFn,
};

use c::clog;
use core::ffi::{c_char, c_double, c_int, c_void};
use core::ptr;

/// `ui_context_menu_render_impl`: rendering is a TODO in C too.
unsafe extern "C" fn render_impl(widget: *mut Widget) {
    if widget.is_null() {
        return;
    }
    // C checks visibility, then has nothing to draw (the background and
    // border are a TODO; the items render themselves).
    // SAFETY: `widget` is a live widget.
    let _visible = unsafe { c::widget_is_visible(widget) };
}

/// `ui_context_menu_layout_impl`: stacks the children vertically.
unsafe extern "C" fn layout_impl(
    widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) {
    // SAFETY: the widget table only holds this for a context menu; its
    // children are live widgets.
    unsafe {
        if widget.is_null() {
            return;
        }
        let menu = widget.cast::<UIContextMenu>();

        let mut current_y: f32 = 5.0; // Padding
        let max_width = (*menu).width;

        let mut i: u32 = 0;
        while i < (*widget).child_count {
            let child = *(*widget).children.add(i as usize);
            c::widget_set_position(child, Vec2::new(5.0, current_y));
            c::widget_set_size(child, Vec2::new(max_width - 10.0, (*child).size.y()));
            current_y += (*child).size.y() + 2.0; // Spacing
            i += 1;
        }

        c::widget_set_size(widget, Vec2::new(max_width, current_y + 5.0));
        (*widget).needs_layout = false;
    }
}

/// `ui_context_menu_measure_impl`.
unsafe extern "C" fn measure_impl(
    widget: *mut Widget,
    _available_width: f32,
    _available_height: f32,
) -> Vec2 {
    if widget.is_null() {
        return Vec2::new(0.0, 0.0);
    }
    // SAFETY: the widget table only holds this for a context menu; its
    // children are live widgets.
    unsafe {
        let menu = widget.cast::<UIContextMenu>();
        let mut total_height: f32 = 10.0; // Padding
        let mut i: u32 = 0;
        while i < (*widget).child_count {
            total_height += (**(*widget).children.add(i as usize)).size.y() + 2.0;
            i += 1;
        }
        Vec2::new((*menu).width, total_height)
    }
}

/// `ui_context_menu_destroy_impl`: frees the item data attached to each child.
unsafe extern "C" fn destroy_impl(widget: *mut Widget) {
    if widget.is_null() {
        return;
    }
    // SAFETY: the widget table only holds this for a context menu; its
    // children are live widgets whose `user_data` is NULL or item data.
    unsafe {
        let mut i: u32 = 0;
        while i < (*widget).child_count {
            let child = *(*widget).children.add(i as usize);
            if !(*child).user_data.is_null() {
                c::memory_free((*child).user_data);
                (*child).user_data = ptr::null_mut();
            }
            i += 1;
        }
    }
}

/// `on_item_click`: the click handler of every item button.
unsafe extern "C" fn on_item_click(_button: *mut UIButton, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let data = user_data.cast::<MenuItemData>();
    // SAFETY: `user_data` is the item data `ui_context_menu_add_item` attached;
    // its menu is NULL or live.
    unsafe {
        if !(*data).menu.is_null() {
            if let Some(on_select) = (*(*data).menu).on_select {
                on_select((*data).menu, (*data).id, (*(*data).menu).user_data);
            }
        }
        // `data->menu` is read again, as in C (the callback may change it).
        if !(*data).menu.is_null() {
            ui_context_menu_hide((*data).menu);
        }
    }
}

/// Creates a context menu: a widget from `widget_create` copied into a larger
/// allocation, hidden, 150 wide, on z layer 2000. Returns NULL when either
/// allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_context_menu_create(name: *const c_char) -> *mut UIContextMenu {
    // SAFETY: `name` is NULL or a C string; every write below is into the new
    // allocation, which is large enough for a UIContextMenu.
    unsafe {
        let menu = c::memory_alloc(size_of::<UIContextMenu>()).cast::<UIContextMenu>();
        if menu.is_null() {
            clog!(ERROR, c"Failed to allocate UI context menu");
            return ptr::null_mut();
        }

        let base = c::widget_create(if name.is_null() {
            c"ContextMenu".as_ptr()
        } else {
            name
        });
        if base.is_null() {
            c::memory_free(menu.cast());
            return ptr::null_mut();
        }

        ptr::copy_nonoverlapping(base.cast::<u8>(), menu.cast::<u8>(), size_of::<Widget>());
        // Shell only: name and children now belong to the menu.
        c::memory_free(base.cast());

        (*menu).active = false;
        (*menu).width = 150.0;
        (*menu).item_height = 24.0;

        (*menu).bg_color = Vec4::new(0.15, 0.15, 0.15, 1.0);
        (*menu).border_color = Vec4::new(0.3, 0.3, 0.3, 1.0);
        (*menu).text_color = Vec4::new(1.0, 1.0, 1.0, 1.0);

        // Deliberate: C leaves these uninitialised.
        (*menu).on_select = None;
        (*menu).user_data = ptr::null_mut();

        (*menu).base.render = Some(render_impl);
        (*menu).base.layout = Some(layout_impl);
        (*menu).base.measure = Some(measure_impl);
        (*menu).base.destroy = Some(destroy_impl);

        (*menu).base.visible = false;
        (*menu).base.z_index = 2000; // Top layer

        menu
    }
}

/// Destroys a context menu: runs its destroy hook, then frees the children
/// array, the name and the menu. Like C, the child widgets themselves are not
/// destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_context_menu_destroy(menu: *mut UIContextMenu) {
    if menu.is_null() {
        return;
    }
    // SAFETY: `menu` came from `ui_context_menu_create` and is not used again.
    unsafe {
        if let Some(destroy) = (*menu).base.destroy {
            destroy(&raw mut (*menu).base);
        }
        if !(*menu).base.children.is_null() {
            c::memory_free((*menu).base.children.cast());
        }
        if !(*menu).base.name.is_null() {
            c::free((*menu).base.name.cast());
        }
        c::memory_free(menu.cast());
    }
}

/// Adds a flat button item labelled `label`; clicking it calls `on_select`
/// with `id` and hides the menu.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_context_menu_add_item(
    menu: *mut UIContextMenu,
    id: c_int,
    label: *const c_char,
) {
    if menu.is_null() {
        return;
    }
    // SAFETY: `menu` is a live menu; `label` is NULL or a C string.
    unsafe {
        let btn = c::ui_button_create(label, label);
        if btn.is_null() {
            return;
        }

        c::ui_button_set_style(btn, c::BUTTON_STYLE_FLAT);
        c::widget_set_size(
            &raw mut (*btn).base,
            Vec2::new((*menu).width - 10.0, (*menu).item_height),
        );
        c::ui_button_set_text_color(btn, (*menu).text_color);

        // Store ID and menu ref.
        let data = c::memory_alloc(size_of::<MenuItemData>()).cast::<MenuItemData>();
        // Deliberate: C writes through NULL here; the port keeps the item
        // without data.
        if !data.is_null() {
            (*data).menu = menu;
            (*data).id = id;
        }

        c::ui_button_set_on_click(btn, Some(on_item_click), data.cast());

        // Also stored in the base widget's user_data so destroy can free it.
        (*btn).base.user_data = data.cast();

        c::widget_add_child(&raw mut (*menu).base, &raw mut (*btn).base);
    }
}

/// Adds a 2-high separator widget in the border colour.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_context_menu_add_separator(menu: *mut UIContextMenu) {
    if menu.is_null() {
        return;
    }
    // SAFETY: `menu` is a live menu.
    unsafe {
        let sep = c::widget_create(c"Separator".as_ptr());
        // Deliberate: C writes through NULL here.
        if sep.is_null() {
            return;
        }
        c::widget_set_size(sep, Vec2::new((*menu).width - 10.0, 2.0));
        (*sep).background_color = (*menu).border_color;

        c::widget_add_child(&raw mut (*menu).base, sep);
    }
}

/// Sets the selection callback and its user data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_context_menu_set_callback(
    menu: *mut UIContextMenu,
    callback: ContextMenuCallback,
    user_data: *mut c_void,
) {
    if menu.is_null() {
        return;
    }
    // SAFETY: `menu` is a live menu.
    unsafe {
        (*menu).on_select = callback;
        (*menu).user_data = user_data;
    }
}

/// Moves the menu to `position`, shows it and marks it active.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_context_menu_show(menu: *mut UIContextMenu, position: Vec2) {
    if menu.is_null() {
        return;
    }
    // SAFETY: `menu` is a live menu.
    unsafe {
        c::widget_set_position(&raw mut (*menu).base, position);
        c::widget_set_visible(&raw mut (*menu).base, true);
        (*menu).active = true;

        clog!(
            INFO,
            c"Show context menu at (%.1f, %.1f)",
            position.x() as c_double,
            position.y() as c_double,
        );
    }
}

/// Hides the menu and marks it inactive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_context_menu_hide(menu: *mut UIContextMenu) {
    if menu.is_null() {
        return;
    }
    // SAFETY: `menu` is a live menu.
    unsafe {
        c::widget_set_visible(&raw mut (*menu).base, false);
        (*menu).active = false;
    }
}

/// Returns the base widget's `visible` flag; false for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_context_menu_is_visible(menu: *const UIContextMenu) -> bool {
    if menu.is_null() {
        return false;
    }
    // SAFETY: `menu` is a live menu.
    unsafe { (*menu).base.visible }
}
