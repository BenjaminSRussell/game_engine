//! `#[repr(C)]` copies of the types in `src/engine/ui/ui_atlas.h`, plus the
//! atlas itself (opaque in the header, defined in `ui_atlas.c`). The `const`
//! checks at the bottom pin sizes and offsets;
//! `tests/parity/ui_atlas_parity_test.c` checks the same numbers on the C side.

use core::mem::offset_of;

/// `UIAtlasRegionType` (a C enum, so `int`-sized).
pub type UIAtlasRegionType = u32;
/// `UI_ATLAS_REGION_TYPE_CUSTOM`.
pub const UI_ATLAS_REGION_TYPE_CUSTOM: UIAtlasRegionType = 0;
/// `UI_ATLAS_REGION_TYPE_GLYPH`.
pub const UI_ATLAS_REGION_TYPE_GLYPH: UIAtlasRegionType = 1;
/// `UI_ATLAS_REGION_TYPE_ICON`.
pub const UI_ATLAS_REGION_TYPE_ICON: UIAtlasRegionType = 2;

/// `UIAtlasRegion`: a rectangle in the atlas and its texture coordinates.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIAtlasRegion {
    /// Caller-owned id; `ui_atlas_alloc` leaves it untouched.
    pub id: u32,
    /// Region kind.
    pub type_: UIAtlasRegionType,
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Left texture coordinate.
    pub u0: f32,
    /// Top texture coordinate.
    pub v0: f32,
    /// Right texture coordinate.
    pub u1: f32,
    /// Bottom texture coordinate.
    pub v1: f32,
    /// Whether the region is stored rotated.
    pub rotated: bool,
}

/// `UIGlyphKey`: the glyph cache key.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UIGlyphKey {
    /// Unicode code point.
    pub codepoint: u32,
    /// Font id.
    pub font_id: u32,
    /// Pixel size.
    pub size: u32,
}

/// `UIGlyphInfo`: a cached glyph.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIGlyphInfo {
    /// Where the glyph's pixels live.
    pub region: UIAtlasRegion,
    /// Horizontal bearing.
    pub bearing_x: i32,
    /// Vertical bearing.
    pub bearing_y: i32,
    /// Horizontal advance.
    pub advance: i32,
}

/// The C `HashMap` (`core/containers/hashmap.h`); only used through pointers.
#[repr(C)]
pub struct HashMap {
    _opaque: [u8; 0],
}

/// `struct UIAtlas` from `ui_atlas.c`, same fields and order, so
/// `memory_alloc(sizeof(UIAtlas))` asks for the same size as C.
#[repr(C)]
pub struct UIAtlas {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Bytes per pixel.
    pub channels: u32,
    /// `width * height * channels` bytes from `memory_alloc`.
    pub pixels: *mut u8,
    /// GPU texture id; 0 means not uploaded. Nothing sets it yet.
    pub texture_id: u32,
    /// Shelf packer: next free x on the current row.
    pub cursor_x: u32,
    /// Shelf packer: top of the current row.
    pub cursor_y: u32,
    /// Shelf packer: tallest padded height on the current row.
    pub current_row_height: u32,
    /// Glyph cache: `UIGlyphKey` -> `UIGlyphInfo`.
    pub glyph_cache: *mut HashMap,
}

const _: () = {
    assert!(size_of::<UIAtlasRegion>() == 44);
    assert!(offset_of!(UIAtlasRegion, u0) == 24);
    assert!(offset_of!(UIAtlasRegion, rotated) == 40);
    assert!(size_of::<UIGlyphKey>() == 12);
    assert!(size_of::<UIGlyphInfo>() == 56);
    assert!(offset_of!(UIGlyphInfo, advance) == 52);
};

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<UIAtlas>() == 48);
    assert!(offset_of!(UIAtlas, pixels) == 16);
    assert!(offset_of!(UIAtlas, texture_id) == 24);
    assert!(offset_of!(UIAtlas, glyph_cache) == 40);
};
