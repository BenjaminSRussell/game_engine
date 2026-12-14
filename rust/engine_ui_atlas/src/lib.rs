//! The UI texture atlas from `src/engine/ui/ui_atlas.c`, ported to Rust: a
//! CPU-side pixel buffer, a shelf packer that hands out padded rectangles with
//! their texture coordinates, and a glyph cache keyed by
//! (codepoint, font, size). Every export keeps its C name and ABI
//! (`ui_atlas.h`). The unified allocator and logger and the generic C
//! `HashMap` are called through [`c`] exactly as the C code calls them, in
//! the same order and with the same sizes.
//!
//! Nothing here touches the GPU: `texture_id` is never set (C neither), and
//! `ui_atlas_debug_save` only logs (a stub in C too).
//!
//! The C quirks are kept: all size and cursor arithmetic is 32-bit and wraps
//! (`width * height * channels`, `width + 1` padding), `ui_atlas_alloc`
//! leaves `out_region->id` untouched, `ui_atlas_resize` drops the contents,
//! and `ui_atlas_set_region_data` clamps only against the right and bottom
//! edges (a region whose `x` lies past the atlas width wraps, as in C; the
//! caller must not pass one).
//!
//! Deliberate differences from C (only where C crashes or is undefined):
//! - `ui_atlas_resize(NULL, ..)` logs the same warning and returns `false`;
//!   C dereferences NULL.
//! - `ui_atlas_set_region_data` copies with `memmove` semantics, so a source
//!   that overlaps the atlas pixels is defined (C `memcpy` is not).

#![allow(
    clippy::missing_safety_doc,
    reason = "every export mirrors a C function; the C header is the contract"
)]

mod c;
#[cfg(test)]
mod tests;
mod types;

pub use types::{
    HashMap, UI_ATLAS_REGION_TYPE_CUSTOM, UI_ATLAS_REGION_TYPE_GLYPH, UI_ATLAS_REGION_TYPE_ICON,
    UIAtlas, UIAtlasRegion, UIAtlasRegionType, UIGlyphInfo, UIGlyphKey,
};

use c::clog;
use core::ffi::{c_char, c_void};
use core::ptr;

/// `glyph_key_hash`: FNV-1a style mix of the three key words.
unsafe extern "C" fn glyph_key_hash(key: *const c_void) -> u32 {
    // SAFETY: the hashmap only passes keys of `sizeof(UIGlyphKey)` bytes.
    let k = unsafe { &*key.cast::<UIGlyphKey>() };
    let mut hash: u32 = 2_166_136_261;
    hash ^= k.codepoint;
    hash = hash.wrapping_mul(16_777_619);
    hash ^= k.font_id;
    hash = hash.wrapping_mul(16_777_619);
    hash ^= k.size;
    hash = hash.wrapping_mul(16_777_619);
    hash
}

/// `glyph_key_equals`.
unsafe extern "C" fn glyph_key_equals(a: *const c_void, b: *const c_void) -> bool {
    // SAFETY: the hashmap only passes keys of `sizeof(UIGlyphKey)` bytes.
    let (ka, kb) = unsafe { (&*a.cast::<UIGlyphKey>(), &*b.cast::<UIGlyphKey>()) };
    ka.codepoint == kb.codepoint && ka.font_id == kb.font_id && ka.size == kb.size
}

/// `ui_atlas_create`: allocates the atlas, a zeroed
/// `width * height * channels` (32-bit, wrapping) pixel buffer and the glyph
/// cache. Returns NULL, freeing what it took, if any allocation fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_create(width: u32, height: u32, channels: u32) -> *mut UIAtlas {
    // SAFETY: every pointer comes from the C allocator and is checked before
    // use; the pixel buffer is `data_size` bytes.
    unsafe {
        let atlas = c::memory_alloc(size_of::<UIAtlas>()).cast::<UIAtlas>();
        if atlas.is_null() {
            clog!(ERROR, c"Failed to allocate UIAtlas structure");
            return ptr::null_mut();
        }

        (*atlas).width = width;
        (*atlas).height = height;
        (*atlas).channels = channels;
        (*atlas).texture_id = 0;

        let data_size = width.wrapping_mul(height).wrapping_mul(channels);
        (*atlas).pixels = c::memory_alloc(data_size as usize).cast::<u8>();
        if (*atlas).pixels.is_null() {
            clog!(ERROR, c"Failed to allocate UIAtlas pixels");
            c::memory_free(atlas.cast());
            return ptr::null_mut();
        }
        ptr::write_bytes((*atlas).pixels, 0, data_size as usize);

        (*atlas).cursor_x = 0;
        (*atlas).cursor_y = 0;
        (*atlas).current_row_height = 0;

        (*atlas).glyph_cache = c::hashmap_create(
            256,
            size_of::<UIGlyphKey>() as u32,
            size_of::<UIGlyphInfo>() as u32,
            glyph_key_hash,
            glyph_key_equals,
        );
        if (*atlas).glyph_cache.is_null() {
            clog!(ERROR, c"Failed to create glyph cache map");
            c::memory_free((*atlas).pixels.cast());
            c::memory_free(atlas.cast());
            return ptr::null_mut();
        }

        clog!(
            INFO,
            c"Created UIAtlas %dx%d (%d channels)",
            width,
            height,
            channels
        );
        atlas
    }
}

/// `ui_atlas_destroy`: frees the cache, the pixels and the atlas. NULL is a
/// no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_destroy(atlas: *mut UIAtlas) {
    if atlas.is_null() {
        return;
    }
    // SAFETY: `atlas` came from `ui_atlas_create`.
    unsafe {
        if !(*atlas).glyph_cache.is_null() {
            c::hashmap_destroy((*atlas).glyph_cache);
        }
        if !(*atlas).pixels.is_null() {
            c::memory_free((*atlas).pixels.cast());
        }
        c::memory_free(atlas.cast());
    }
    clog!(INFO, c"Destroyed UIAtlas");
}

/// `ui_atlas_clear`: zeroes the pixels, resets the packer and empties the
/// glyph cache. NULL is a no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_clear(atlas: *mut UIAtlas) {
    if atlas.is_null() {
        return;
    }
    // SAFETY: `atlas` came from `ui_atlas_create`; the pixel buffer holds
    // `width * height * channels` bytes (wrapping, as allocated).
    unsafe {
        let a = &mut *atlas;
        let data_size = a.width.wrapping_mul(a.height).wrapping_mul(a.channels);
        ptr::write_bytes(a.pixels, 0, data_size as usize);
        a.cursor_x = 0;
        a.cursor_y = 0;
        a.current_row_height = 0;
        c::hashmap_clear(a.glyph_cache);
    }
}

/// `ui_atlas_resize`: reallocates the pixel buffer to the new size and
/// clears everything (contents are lost). Returns `false` if the
/// reallocation fails, leaving the atlas as it was.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_resize(
    atlas: *mut UIAtlas,
    new_width: u32,
    new_height: u32,
) -> bool {
    clog!(
        WARN,
        c"UIAtlas resize not fully implemented, data will be lost"
    );
    if atlas.is_null() {
        // C dereferences NULL here.
        return false;
    }
    // SAFETY: `atlas` came from `ui_atlas_create`.
    unsafe {
        let size = new_width
            .wrapping_mul(new_height)
            .wrapping_mul((*atlas).channels);
        let new_pixels = c::memory_realloc((*atlas).pixels.cast(), size as usize).cast::<u8>();
        if new_pixels.is_null() {
            return false;
        }
        (*atlas).pixels = new_pixels;
        (*atlas).width = new_width;
        (*atlas).height = new_height;
        ui_atlas_clear(atlas);
    }
    true
}

/// `ui_atlas_get_width`: 0 for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_get_width(atlas: *const UIAtlas) -> u32 {
    // SAFETY: NULL or a live atlas.
    unsafe { atlas.as_ref() }.map_or(0, |a| a.width)
}

/// `ui_atlas_get_height`: 0 for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_get_height(atlas: *const UIAtlas) -> u32 {
    // SAFETY: NULL or a live atlas.
    unsafe { atlas.as_ref() }.map_or(0, |a| a.height)
}

/// `ui_atlas_get_texture_id`: 0 for NULL (and always 0 today).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_get_texture_id(atlas: *const UIAtlas) -> u32 {
    // SAFETY: NULL or a live atlas.
    unsafe { atlas.as_ref() }.map_or(0, |a| a.texture_id)
}

/// `ui_atlas_get_data`: the raw pixel buffer, NULL for NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_get_data(atlas: *const UIAtlas) -> *const u8 {
    // SAFETY: NULL or a live atlas.
    unsafe { atlas.as_ref() }.map_or(ptr::null(), |a| a.pixels.cast_const())
}

/// `ui_atlas_alloc`: shelf-packs a `width` x `height` rectangle plus one pixel
/// of padding on the right and bottom. Starts a new row when the current one
/// is too narrow; returns `false` (and logs) when the atlas is full. The new
/// row is started even when the allocation then fails, as in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_alloc(
    atlas: *mut UIAtlas,
    width: u32,
    height: u32,
    out_region: *mut UIAtlasRegion,
) -> bool {
    if atlas.is_null() || out_region.is_null() {
        return false;
    }
    // SAFETY: both pointers are non-NULL and point at live objects.
    let (a, out) = unsafe { (&mut *atlas, &mut *out_region) };

    let pad: u32 = 1;
    let padded_width = width.wrapping_add(pad);
    let padded_height = height.wrapping_add(pad);

    if a.cursor_x.wrapping_add(padded_width) > a.width {
        a.cursor_x = 0;
        a.cursor_y = a.cursor_y.wrapping_add(a.current_row_height);
        a.current_row_height = 0;
    }

    if a.cursor_y.wrapping_add(padded_height) > a.height {
        clog!(WARN, c"UIAtlas is full");
        return false;
    }

    out.x = a.cursor_x;
    out.y = a.cursor_y;
    out.width = width;
    out.height = height;
    out.type_ = UI_ATLAS_REGION_TYPE_CUSTOM;
    out.rotated = false;

    // `(float)x / atlas->width`: both sides converted to float, then divided.
    out.u0 = out.x as f32 / a.width as f32;
    out.v0 = out.y as f32 / a.height as f32;
    out.u1 = out.x.wrapping_add(width) as f32 / a.width as f32;
    out.v1 = out.y.wrapping_add(height) as f32 / a.height as f32;

    a.cursor_x = a.cursor_x.wrapping_add(padded_width);
    if padded_height > a.current_row_height {
        a.current_row_height = padded_height;
    }
    true
}

/// `ui_atlas_set_region_data`: copies `region->height` rows of
/// `region->width * channels` bytes from `data` (rows `stride` bytes apart)
/// into the atlas at the region's position, stopping at the bottom edge and
/// clipping at the right edge. Any NULL argument (or no pixel buffer) is a
/// no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_set_region_data(
    atlas: *mut UIAtlas,
    region: *const UIAtlasRegion,
    data: *const u8,
    stride: u32,
) {
    if atlas.is_null() || region.is_null() || data.is_null() {
        return;
    }
    // SAFETY: non-NULL pointers to a live atlas and region.
    let (a, r) = unsafe { (&*atlas, &*region) };
    if a.pixels.is_null() {
        return;
    }
    for y in 0..r.height {
        let src_idx = y.wrapping_mul(stride);
        let dst_idx =
            r.y.wrapping_add(y)
                .wrapping_mul(a.width)
                .wrapping_add(r.x)
                .wrapping_mul(a.channels);

        if r.y.wrapping_add(y) >= a.height {
            break;
        }
        let mut copy_width = r.width;
        if r.x.wrapping_add(copy_width) > a.width {
            copy_width = a.width.wrapping_sub(r.x);
        }
        // SAFETY: as in C, the caller guarantees `data` holds every source
        // row and that the region starts inside the atlas, which keeps the
        // clipped destination inside the pixel buffer.
        unsafe {
            ptr::copy(
                data.add(src_idx as usize),
                a.pixels.add(dst_idx as usize),
                copy_width.wrapping_mul(a.channels) as usize,
            );
        }
    }
}

/// `ui_atlas_get_glyph`: looks `key` up in the glyph cache and copies the hit
/// to `out_glyph` (if non-NULL). `false` for a miss or a NULL atlas.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_get_glyph(
    atlas: *mut UIAtlas,
    key: UIGlyphKey,
    out_glyph: *mut UIGlyphInfo,
) -> bool {
    if atlas.is_null() {
        return false;
    }
    // SAFETY: a live atlas; the cache stores `UIGlyphInfo` values.
    unsafe {
        let result = c::hashmap_get((*atlas).glyph_cache, (&raw const key).cast());
        if result.is_null() {
            return false;
        }
        if !out_glyph.is_null() {
            *out_glyph = *result.cast::<UIGlyphInfo>();
        }
    }
    true
}

/// `ui_atlas_add_glyph`: inserts (or replaces) `key` in the glyph cache.
/// `glyph` goes to `hashmap_insert` as is. NULL atlas is a no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_add_glyph(
    atlas: *mut UIAtlas,
    key: UIGlyphKey,
    glyph: *const UIGlyphInfo,
) {
    if atlas.is_null() {
        return;
    }
    // SAFETY: a live atlas; `glyph` is passed through like C does.
    unsafe {
        c::hashmap_insert((*atlas).glyph_cache, (&raw const key).cast(), glyph.cast());
    }
}

/// `ui_atlas_debug_save`: a stub in C; logs the file name and saves nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ui_atlas_debug_save(atlas: *const UIAtlas, filename: *const c_char) {
    let _ = atlas;
    clog!(INFO, c"Saved atlas debug image to %s (stub)", filename);
}
