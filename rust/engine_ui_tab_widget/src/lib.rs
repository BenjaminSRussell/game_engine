//! The tab widget from `src/engine/ui/widgets/tab_widget.c`, ported to Rust.
//! Every export keeps its C name and ABI (`tab_widget.h`). The widget base
//! (`widget.c`), the button (`button.c`) and the unified allocator and logger
//! stay in C and are called through [`c`]; the private layout and destroy
//! functions are installed in the widget's function table and the private
//! click handler is registered on each tab button, exactly as in C.
//!
//! A tab widget is a `Widget` with two children: a header container holding
//! one button per tab and a content container holding one content widget per
//! tab. Only the active tab's content is visible.
//!
//! Deliberate differences from the C code (all where C reads out of bounds or
//! dereferences NULL):
//! - `tab_widget_set_active_tab` indexes the header's and content's
//!   `children` arrays without checking the index against their counts (only
//!   the content count is checked for the new tab, only the header count for
//!   the old one). The port reads a slot the same way while it lies inside the
//!   allocated array (`child_capacity`), so it sees what C sees; past the end,
//!   or with no array, it uses NULL (C reads out of bounds or crashes), and the
//!   widget functions ignore NULL. This happens only when a `button_create`
//!   failed, so the header has fewer buttons than the content has pages.
//! - The layout function and the click handler return at once for a NULL
//!   widget / NULL user data, where C dereferences it.
//!
//! Every other behaviour matches C, including the quirks: when a container
//! fails to be created, the name copied by `widget_init` leaks; a failed
//! `button_create` still adds the content page, so tab indices and button
//! indices drift apart; `header_background_color` is never written.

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
    BoxEdges, Button, TabWidget, UIEvent, UIEventCallback, Vec2, Vec4, Widget, WidgetEventFn,
    WidgetFn, WidgetLayoutFn, WidgetMeasureFn,
};

use c::log_ui_error;
use core::ffi::{c_char, c_void};
use core::ptr;

/// The header height a new tab widget gets.
const DEFAULT_HEADER_HEIGHT: f32 = 30.0;
/// Every tab button is this wide ("Fixed width for now" in C).
const TAB_BUTTON_WIDTH: f32 = 100.0;
/// The gap after each tab button.
const TAB_BUTTON_GAP: f32 = 2.0;

/// `parent->children[index]`, read like C while the slot lies inside the
/// allocated array; NULL past it (where C reads out of bounds).
unsafe fn child_slot(parent: *mut Widget, index: u32) -> *mut Widget {
    // SAFETY: `parent` is a live widget whose `children` array holds
    // `child_capacity` slots (widget.c keeps `child_count <= child_capacity`).
    unsafe {
        if (*parent).children.is_null() || index >= (*parent).child_capacity {
            ptr::null_mut()
        } else {
            *(*parent).children.add(index as usize)
        }
    }
}

/// `tab_widget_destroy`: nothing of its own to free; `widget_destroy` frees
/// the two containers as children and then the widget itself.
unsafe extern "C" fn destroy_impl(_widget: *mut Widget) {}

/// `tab_widget_layout`: lays the buttons out left to right in the header and
/// gives the active page the rest of the space.
unsafe extern "C" fn layout_impl(widget: *mut Widget, available_width: f32, available_height: f32) {
    if widget.is_null() {
        // Deliberate: C dereferences it.
        return;
    }
    let tabs = widget.cast::<TabWidget>();
    // SAFETY: the widget table only holds this for a tab widget, whose
    // containers are live widgets. Fields are re-read after every call, like
    // C, because a child's layout function may change them.
    unsafe {
        c::widget_set_position((*tabs).header_container, Vec2::new(0.0, 0.0));
        c::widget_set_size(
            (*tabs).header_container,
            Vec2::new(available_width, (*tabs).header_height),
        );

        let mut x_offset = 0.0f32;
        let mut i = 0u32;
        while i < (*(*tabs).header_container).child_count {
            let btn = *(*(*tabs).header_container).children.add(i as usize);
            let btn_width = TAB_BUTTON_WIDTH;
            c::widget_set_position(btn, Vec2::new(x_offset, 0.0));
            c::widget_set_size(btn, Vec2::new(btn_width, (*tabs).header_height));
            x_offset += btn_width + TAB_BUTTON_GAP;

            if let Some(layout) = (*btn).layout {
                layout(btn, btn_width, (*tabs).header_height);
            }
            i += 1;
        }

        c::widget_set_position(
            (*tabs).content_container,
            Vec2::new(0.0, (*tabs).header_height),
        );
        c::widget_set_size(
            (*tabs).content_container,
            Vec2::new(available_width, available_height - (*tabs).header_height),
        );

        let active = (*tabs).active_tab_index;
        if active >= 0 && (active as u32) < (*(*tabs).content_container).child_count {
            let content = *(*(*tabs).content_container)
                .children
                .add((*tabs).active_tab_index as usize);
            c::widget_set_position(content, Vec2::new(0.0, 0.0));
            c::widget_set_size(
                content,
                Vec2::new(available_width, available_height - (*tabs).header_height),
            );
            if let Some(layout) = (*content).layout {
                layout(
                    content,
                    available_width,
                    available_height - (*tabs).header_height,
                );
            }
        }
    }
}

/// `on_tab_button_click`: activates the tab whose header button was clicked.
unsafe extern "C" fn on_tab_button_click(
    widget: *mut Widget,
    _event: *mut UIEvent,
    user_data: *mut c_void,
) -> bool {
    let tabs = user_data.cast::<TabWidget>();
    if tabs.is_null() {
        // Deliberate: C dereferences it.
        return false;
    }
    // SAFETY: `tab_widget_add_tab` registers this with the live tab widget as
    // its user data.
    unsafe {
        let mut i = 0u32;
        while i < (*(*tabs).header_container).child_count {
            if *(*(*tabs).header_container).children.add(i as usize) == widget {
                tab_widget_set_active_tab(tabs, i as i32);
                return true;
            }
            i += 1;
        }
    }
    false
}

/// Creates a tab widget with empty header and content containers. Returns
/// NULL when an allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tab_widget_create(name: *const c_char) -> *mut TabWidget {
    // SAFETY: `name` is NULL or a C string; every write below is into the new
    // allocation, which is large enough for a TabWidget.
    unsafe {
        let tabs = c::memory_alloc(size_of::<TabWidget>()).cast::<TabWidget>();
        if tabs.is_null() {
            log_ui_error!(c"Failed to allocate TabWidget");
            return ptr::null_mut();
        }

        if !c::widget_init(&raw mut (*tabs).widget, name) {
            c::memory_free(tabs.cast());
            return ptr::null_mut();
        }

        (*tabs).widget.destroy = Some(destroy_impl);
        (*tabs).widget.layout = Some(layout_impl);

        (*tabs).header_container = c::widget_create(c"TabHeader".as_ptr());
        (*tabs).content_container = c::widget_create(c"TabContent".as_ptr());

        if (*tabs).header_container.is_null() || (*tabs).content_container.is_null() {
            log_ui_error!(c"Failed to create tab containers");
            if !(*tabs).header_container.is_null() {
                c::widget_destroy((*tabs).header_container);
            }
            if !(*tabs).content_container.is_null() {
                c::widget_destroy((*tabs).content_container);
            }
            // Like C, the name widget_init copied is not freed.
            c::memory_free(tabs.cast());
            return ptr::null_mut();
        }

        (*tabs).header_height = DEFAULT_HEADER_HEIGHT;
        // The width is set properly by the layout function.
        c::widget_set_size(
            (*tabs).header_container,
            Vec2::new(100.0, (*tabs).header_height),
        );

        c::widget_add_child(tabs.cast(), (*tabs).header_container);
        c::widget_add_child(tabs.cast(), (*tabs).content_container);

        (*tabs).active_tab_index = -1;
        (*tabs).active_tab_color = Vec4::new(0.3, 0.3, 0.3, 1.0);
        (*tabs).inactive_tab_color = Vec4::new(0.2, 0.2, 0.2, 1.0);

        tabs
    }
}

/// Adds a tab: a header button titled `title` and the (hidden) page
/// `content`. The first tab added becomes active.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tab_widget_add_tab(
    tabs: *mut TabWidget,
    title: *const c_char,
    content: *mut Widget,
) {
    if tabs.is_null() || content.is_null() {
        return;
    }
    // SAFETY: `tabs` is a live tab widget, `content` a live widget and
    // `title` NULL or a C string.
    unsafe {
        let btn = c::button_create(c"TabButton".as_ptr(), title);
        if !btn.is_null() {
            c::widget_set_background_color(btn.cast(), (*tabs).inactive_tab_color);
            c::button_set_on_click(btn, Some(on_tab_button_click), tabs.cast());
            c::widget_add_child((*tabs).header_container, btn.cast());
        }

        c::widget_set_visible(content, false);
        c::widget_add_child((*tabs).content_container, content);

        if (*tabs).active_tab_index == -1 {
            tab_widget_set_active_tab(tabs, 0);
        }
    }
}

/// Makes tab `index` active: its button gets the active colour and its page is
/// shown; the previous tab's button and page go back. An index outside the
/// pages is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tab_widget_set_active_tab(tabs: *mut TabWidget, index: i32) {
    if tabs.is_null() {
        return;
    }
    // SAFETY: `tabs` is a live tab widget; `child_slot` bounds every read that
    // C leaves unchecked.
    unsafe {
        if index < 0 || index as u32 >= (*(*tabs).content_container).child_count {
            return;
        }

        if (*tabs).active_tab_index >= 0
            && ((*tabs).active_tab_index as u32) < (*(*tabs).header_container).child_count
        {
            let prev_btn = child_slot((*tabs).header_container, (*tabs).active_tab_index as u32);
            c::widget_set_background_color(prev_btn, (*tabs).inactive_tab_color);

            let prev_content =
                child_slot((*tabs).content_container, (*tabs).active_tab_index as u32);
            c::widget_set_visible(prev_content, false);
        }

        (*tabs).active_tab_index = index;

        if (*tabs).active_tab_index >= 0 {
            let curr_btn = child_slot((*tabs).header_container, (*tabs).active_tab_index as u32);
            c::widget_set_background_color(curr_btn, (*tabs).active_tab_color);

            let curr_content =
                child_slot((*tabs).content_container, (*tabs).active_tab_index as u32);
            c::widget_set_visible(curr_content, true);
        }

        c::widget_invalidate_layout(tabs.cast());
    }
}

/// Returns the active tab's index; -1 for NULL or a widget with no tabs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tab_widget_get_active_tab(tabs: *const TabWidget) -> i32 {
    if tabs.is_null() {
        return -1;
    }
    // SAFETY: `tabs` is a live tab widget.
    unsafe { (*tabs).active_tab_index }
}
