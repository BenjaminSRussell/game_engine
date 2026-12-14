//! The combo box widget from `src/engine/ui/widgets/combobox.c`, ported to
//! Rust. Every export keeps its C name and ABI (`combobox.h`). The widget
//! base (`widget.c`) and the unified allocator stay in C and are called
//! through [`c`]. The combo box is a plain `Widget` whose `user_data` points
//! at a [`ComboBoxData`]; its private destroy hook and event handlers are
//! installed exactly as in C, and the dropdown items are child widgets of the
//! list container, rebuilt on every refresh.
//!
//! Deliberate differences from the C code (all where C dereferences NULL):
//! - The click handlers return false for a NULL event, and the item handler
//!   ignores a NULL item widget.
//! - `combobox_create` skips the colour and `z_index` writes on the arrow
//!   button or the list container when `widget_create` failed for it; the
//!   `widget_*` calls on them still happen (they ignore NULL).
//! - The list refresh skips an item whose `widget_create` failed (no row, no
//!   height for it).
//! - `combobox_add_item` does nothing when the item array failed to allocate
//!   in `combobox_create`.
//!
//! Every other behaviour matches C, including the quirks: the first item added
//! is selected (and reported to `on_select`); `combobox_clear_items` and an
//! out-of-range `combobox_select_index` leave the label text alone; removing
//! the selected item selects item 0; the item array never shrinks; clicking
//! an item selects it and then toggles the list (closing it); the arrow
//! button's click handler toggles the arrow widget itself, which has no combo
//! data, so it claims the click and does nothing.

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
    BoxEdges, ComboBoxData, ComboBoxSelectCallback, UIEvent, UIEventCallback, UIEventData,
    UIEventHandler, UIKeyboardEvent, UIMouseEvent, Vec2, Vec4, Widget, WidgetEventFn, WidgetFn,
    WidgetLayoutFn, WidgetMeasureFn,
};

use core::ffi::{c_char, c_int, c_void};
use core::ptr;

/// `UI_EVENT_MOUSE_CLICK`.
const UI_EVENT_MOUSE_CLICK: u32 = 6;
/// The fixed height of one dropdown row.
const ITEM_HEIGHT: f32 = 25.0;

/// `get_data`: the widget's `ComboBoxData`, or NULL.
unsafe fn get_data(widget: *const Widget) -> *mut ComboBoxData {
    // SAFETY: `widget` is NULL or a live widget.
    unsafe {
        if widget.is_null() || (*widget).user_data.is_null() {
            return ptr::null_mut();
        }
        (*widget).user_data.cast()
    }
}

/// `combobox_destroy_internal`: the widget's destroy hook. Frees the items and
/// the data, and clears `user_data`; `widget_destroy` frees the children.
unsafe extern "C" fn destroy_internal(widget: *mut Widget) {
    // SAFETY: the hook is only installed on a combo box.
    unsafe {
        let data = get_data(widget);
        if data.is_null() {
            return;
        }
        if !(*data).items.is_null() {
            for i in 0..(*data).item_count as usize {
                let item = *(*data).items.add(i);
                if !item.is_null() {
                    c::free(item.cast());
                }
            }
            c::memory_free((*data).items.cast());
        }
        c::memory_free(data.cast());
        (*widget).user_data = ptr::null_mut();
    }
}

/// `on_item_clicked`: the item's parent is the list container, whose parent is
/// the combo box; `user_data` is the item's index.
unsafe fn on_item_clicked(item_widget: *mut Widget, event: *mut UIEvent, user_data: *mut c_void) {
    // SAFETY: `event` is live; `item_widget` is NULL (deliberately ignored) or
    // a live widget whose parents are NULL or live.
    unsafe {
        if (*event).r#type != UI_EVENT_MOUSE_CLICK || item_widget.is_null() {
            return;
        }
        let list = (*item_widget).parent;
        if list.is_null() {
            return;
        }
        let combo = (*list).parent;
        if combo.is_null() {
            return;
        }
        // C: `(int)(intptr_t)user_data`.
        let index = user_data as isize as c_int;
        combobox_select_index(combo, index);
        combobox_toggle(combo); // Close.
        (*event).handled = true;
        (*event).stop_propagation = true;
    }
}

/// `on_item_event_proxy`: the click handler on every dropdown row.
unsafe extern "C" fn on_item_event_proxy(
    widget: *mut Widget,
    event: *mut UIEvent,
    user_data: *mut c_void,
) -> bool {
    // Deliberate: NULL event returns false (C dereferences it).
    if event.is_null() {
        return false;
    }
    // SAFETY: `event` is live; `widget` is the row the handler is on.
    unsafe {
        if (*event).r#type == UI_EVENT_MOUSE_CLICK {
            on_item_clicked(widget, event, user_data);
            return true;
        }
    }
    false
}

/// `on_combobox_click`: the click handler on the combo box and its arrow.
unsafe extern "C" fn on_combobox_click(
    widget: *mut Widget,
    event: *mut UIEvent,
    _user_data: *mut c_void,
) -> bool {
    // Deliberate: NULL event returns false (C dereferences it).
    if event.is_null() {
        return false;
    }
    // SAFETY: `event` is live; `widget` is NULL or a live widget.
    unsafe {
        if (*event).r#type == UI_EVENT_MOUSE_CLICK {
            combobox_toggle(widget);
            return true;
        }
    }
    false
}

/// `snprintf(name, 32, "item_%u", i)` into `buf`; never truncates.
fn item_name(buf: &mut [u8; 32], i: u32) -> *const c_char {
    let prefix = b"item_";
    buf[..prefix.len()].copy_from_slice(prefix);
    let mut digits = [0u8; 10];
    let mut n = 0;
    let mut v = i;
    loop {
        digits[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    for k in 0..n {
        buf[prefix.len() + k] = digits[n - 1 - k];
    }
    buf[prefix.len() + n] = 0;
    buf.as_ptr().cast()
}

/// `refresh_list_ui`: destroys every row of the list container and builds one
/// row per item, then sizes the container (capped at `max_dropdown_height`
/// when that is positive).
unsafe fn refresh_list_ui(combobox: *mut Widget) {
    // SAFETY: `combobox` is NULL or a live widget; the list container and its
    // children are live widgets owned by `widget.c`.
    unsafe {
        let data = get_data(combobox);
        if data.is_null() || (*data).list_container.is_null() {
            return;
        }
        let list = (*data).list_container;

        // `widget_remove_child` lowers `child_count` (a raw-pointer read, so
        // clippy cannot see the change).
        loop {
            let count = (*list).child_count;
            if count == 0 {
                break;
            }
            let child = *(*list).children.add(count as usize - 1);
            c::widget_remove_child(list, child);
            c::widget_destroy(child);
        }

        let mut y_offset = 0.0f32;
        let mut i = 0u32;
        while i < (*data).item_count {
            let mut name = [0u8; 32];
            let item = c::widget_create(item_name(&mut name, i));
            // Deliberate: skip a row whose widget failed (C crashes on it).
            if !item.is_null() {
                c::widget_set_size(item, Vec2::new((*list).size.x(), ITEM_HEIGHT));
                c::widget_set_position(item, Vec2::new(0.0, y_offset));

                (*item).background_color = Vec4::new(0.3, 0.3, 0.3, 1.0);
                (*item).text_color = Vec4::new(1.0, 1.0, 1.0, 1.0);
                (*item).hoverable = true;

                c::widget_set_text(item, *(*data).items.add(i as usize));
                c::widget_add_event_handler(
                    item,
                    UI_EVENT_MOUSE_CLICK,
                    Some(on_item_event_proxy),
                    i as usize as *mut c_void,
                );
                c::widget_add_child(list, item);
                y_offset += ITEM_HEIGHT;
            }
            i += 1;
        }

        let mut list_height = y_offset;
        if (*data).max_dropdown_height > 0.0 && list_height > (*data).max_dropdown_height {
            list_height = (*data).max_dropdown_height;
        }
        c::widget_set_size(list, Vec2::new((*list).size.x(), list_height));
    }
}

/// Creates a combo box: a widget with a label, an arrow button and a hidden
/// list container as children, and a click handler on itself and the arrow
/// that opens and closes the list. Returns NULL when the widget or its data
/// cannot be allocated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_create(name: *const c_char) -> *mut Widget {
    // SAFETY: `name` is NULL or a C string; every widget written to is either
    // NULL-checked or passed to a `widget_*` function that accepts NULL.
    unsafe {
        let widget = c::widget_create(name);
        if widget.is_null() {
            return ptr::null_mut();
        }

        let data = c::memory_alloc(size_of::<ComboBoxData>()).cast::<ComboBoxData>();
        if data.is_null() {
            c::widget_destroy(widget);
            return ptr::null_mut();
        }

        ptr::write_bytes(data.cast::<u8>(), 0, size_of::<ComboBoxData>());
        (*data).max_dropdown_height = 200.0;
        (*data).selected_index = -1;
        (*data).item_capacity = 8;
        (*data).items =
            c::memory_alloc(size_of::<*mut c_char>() * (*data).item_capacity as usize).cast();

        (*widget).user_data = data.cast();
        (*widget).destroy = Some(destroy_internal);

        c::widget_set_size(widget, Vec2::new(150.0, 30.0));
        (*widget).background_color = Vec4::new(0.2, 0.2, 0.2, 1.0);
        (*widget).border_color = Vec4::new(0.5, 0.5, 0.5, 1.0);
        (*widget).border_width = 1.0;

        // Label (the selected text).
        let label = c::widget_create(c"combo_label".as_ptr());
        (*data).label_widget = label;
        c::widget_set_position(label, Vec2::new(5.0, 5.0));
        c::widget_set_size(label, Vec2::new(120.0, 20.0));
        c::widget_set_text(label, c"Select...".as_ptr());
        c::widget_add_child(widget, label);

        // Arrow button.
        let button = c::widget_create(c"combo_arrow".as_ptr());
        (*data).button_widget = button;
        c::widget_set_position(button, Vec2::new(130.0, 5.0));
        c::widget_set_size(button, Vec2::new(20.0, 20.0));
        if !button.is_null() {
            (*button).background_color = Vec4::new(0.4, 0.4, 0.4, 1.0);
        }
        c::widget_add_child(widget, button);

        // List container (hidden, below the main widget, on top).
        let list = c::widget_create(c"combo_list".as_ptr());
        (*data).list_container = list;
        c::widget_set_visible(list, false);
        c::widget_set_position(list, Vec2::new(0.0, 30.0));
        c::widget_set_size(list, Vec2::new(150.0, 0.0));
        if !list.is_null() {
            (*list).background_color = Vec4::new(0.25, 0.25, 0.25, 1.0);
            (*list).z_index = 100;
        }
        c::widget_add_child(widget, list);

        c::widget_add_event_handler(
            widget,
            UI_EVENT_MOUSE_CLICK,
            Some(on_combobox_click),
            ptr::null_mut(),
        );
        c::widget_add_event_handler(
            (*data).button_widget,
            UI_EVENT_MOUSE_CLICK,
            Some(on_combobox_click),
            ptr::null_mut(),
        );

        widget
    }
}

/// Appends a copy of `text` (NULL is ignored), growing the item array by
/// doubling. The first item added to a combo box with no selection becomes
/// the selection; an open list is rebuilt.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_add_item(combobox: *mut Widget, text: *const c_char) {
    // SAFETY: `combobox` is NULL or a live widget; `text` is NULL or a C string.
    unsafe {
        let data = get_data(combobox);
        if data.is_null() || text.is_null() {
            return;
        }
        // Deliberate: C writes through the NULL array.
        if (*data).items.is_null() {
            return;
        }

        if (*data).item_count >= (*data).item_capacity {
            let new_capacity = (*data).item_capacity.wrapping_mul(2);
            let new_items = c::memory_realloc(
                (*data).items.cast(),
                size_of::<*mut c_char>() * new_capacity as usize,
            )
            .cast::<*mut c_char>();
            if new_items.is_null() {
                return;
            }
            (*data).items = new_items;
            (*data).item_capacity = new_capacity;
        }

        *(*data).items.add((*data).item_count as usize) = c::strdup(text);
        (*data).item_count += 1;

        if (*data).selected_index == -1 {
            combobox_select_index(combobox, 0);
        }

        if (*data).is_open {
            refresh_list_ui(combobox);
        }
    }
}

/// Removes the item at `index` (out of range is ignored), keeping the
/// selection on the same item; removing the selected item selects item 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_remove_item(combobox: *mut Widget, index: c_int) {
    // SAFETY: `combobox` is NULL or a live widget.
    unsafe {
        let data = get_data(combobox);
        if data.is_null() || index < 0 || index >= (*data).item_count as c_int {
            return;
        }

        let items = (*data).items;
        c::free((*items.add(index as usize)).cast());
        let mut i = index;
        while i < (*data).item_count as c_int - 1 {
            *items.add(i as usize) = *items.add(i as usize + 1);
            i += 1;
        }
        (*data).item_count -= 1;

        if (*data).selected_index == index {
            (*data).selected_index = -1;
            if (*data).item_count > 0 {
                combobox_select_index(combobox, 0);
            }
        } else if (*data).selected_index > index {
            (*data).selected_index -= 1;
        }

        if (*data).is_open {
            refresh_list_ui(combobox);
        }
    }
}

/// Frees every item and clears the selection (the label text stays).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_clear_items(combobox: *mut Widget) {
    // SAFETY: `combobox` is NULL or a live widget.
    unsafe {
        let data = get_data(combobox);
        if data.is_null() {
            return;
        }
        for i in 0..(*data).item_count as usize {
            c::free((*(*data).items.add(i)).cast());
        }
        (*data).item_count = 0;
        (*data).selected_index = -1;

        if (*data).is_open {
            refresh_list_ui(combobox);
        }
    }
}

/// Selects the item at `index`: sets the label text and calls `on_select`.
/// An out-of-range index clears the selection without a callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_select_index(combobox: *mut Widget, index: c_int) {
    // SAFETY: `combobox` is NULL or a live widget.
    unsafe {
        let data = get_data(combobox);
        if data.is_null() {
            return;
        }
        if index >= 0 && index < (*data).item_count as c_int {
            (*data).selected_index = index;
            let text = *(*data).items.add(index as usize);
            c::widget_set_text((*data).label_widget, text);
            if let Some(on_select) = (*data).on_select {
                on_select(combobox, index, text, (*data).callback_user_data);
            }
        } else {
            (*data).selected_index = -1;
        }
    }
}

/// The selected index; -1 for none or a NULL / non-combo widget.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_get_selected_index(combobox: *const Widget) -> c_int {
    // SAFETY: `combobox` is NULL or a live widget.
    unsafe {
        let data = get_data(combobox);
        if data.is_null() {
            -1
        } else {
            (*data).selected_index
        }
    }
}

/// The selected item's text (owned by the combo box), or NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_get_selected_text(combobox: *const Widget) -> *const c_char {
    // SAFETY: `combobox` is NULL or a live widget.
    unsafe {
        let data = get_data(combobox);
        if data.is_null()
            || (*data).selected_index < 0
            || (*data).selected_index >= (*data).item_count as c_int
        {
            return ptr::null();
        }
        *(*data).items.add((*data).selected_index as usize)
    }
}

/// Sets the selection callback and its user data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_set_on_select(
    combobox: *mut Widget,
    callback: ComboBoxSelectCallback,
    user_data: *mut c_void,
) {
    // SAFETY: `combobox` is NULL or a live widget.
    unsafe {
        let data = get_data(combobox);
        if !data.is_null() {
            (*data).on_select = callback;
            (*data).callback_user_data = user_data;
        }
    }
}

/// Sets the dropdown height cap (zero or negative, or NaN, means no cap). It
/// takes effect at the next list refresh.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_set_max_height(combobox: *mut Widget, height: f32) {
    // SAFETY: `combobox` is NULL or a live widget.
    unsafe {
        let data = get_data(combobox);
        if !data.is_null() {
            (*data).max_dropdown_height = height;
        }
    }
}

/// Opens or closes the dropdown list; opening rebuilds it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn combobox_toggle(combobox: *mut Widget) {
    // SAFETY: `combobox` is NULL or a live widget.
    unsafe {
        let data = get_data(combobox);
        if data.is_null() {
            return;
        }
        (*data).is_open = !(*data).is_open;
        c::widget_set_visible((*data).list_container, (*data).is_open);
        if (*data).is_open {
            refresh_list_ui(combobox);
        }
    }
}
