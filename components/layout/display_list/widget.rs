/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Painting specific to native widgets.

use std::sync::LazyLock;

use app_units::Au;
use icu_locale_core::subtags::Language;
use log::debug;
use servo_arc::Arc as ServoArc;
use style::properties::ComputedValues;
use style::properties::style_structs::Font as FontStyle;
use style::values::computed::font::{FontFamily, GenericFontFamily};
use webrender_api::units::{LayoutPoint, LayoutRect};
use webrender_api::{ColorF, GlyphInstance};

use super::DisplayListBuilder;
use super::paint_traversal::TraversalState;

/// The character painted as the check mark.
const CHECKMARK_CHARACTER: char = '\u{2714}';

/// The character that follows [`CHECKMARK_CHARACTER`] in font fallback lookups: the text
/// presentation selector. It makes font fallback prefer a non-color font, without depending on
/// the default presentation of the check mark, which could change in a Unicode update.
const CHECKMARK_PRESENTATION_SELECTOR: char = '\u{FE0E}';

/// The fraction of the checkbox's side that the larger dimension of the check mark's ink box
/// fills.
// TODO: Tune this value. It is a first estimate.
const CHECKMARK_INK_RATIO: f32 = 0.72;

/// The font size at which the ink box is measured, before it is scaled to the checkbox.
const CHECKMARK_REFERENCE_SIZE_PX: f32 = 100.0;

/// The smallest accepted ink box, as a fraction of the reference size. This keeps the derived
/// font size from becoming huge for a nearly empty glyph.
const CHECKMARK_MINIMUM_INK_RATIO: f32 = 0.1;

/// The font style used to look up the check mark: the initial font values with the generic
/// `sans-serif` family. A generic family never matches an author's `@font-face` rules.
static CHECKMARK_FONT_STYLE: LazyLock<ServoArc<FontStyle>> = LazyLock::new(|| {
    let mut font = FontStyle::initial_values();
    font.font_family = FontFamily::generic(GenericFontFamily::SansSerif).clone();
    font.compute_font_hash();
    ServoArc::new(font)
});

/// Build the display list item for the check mark of a checked checkbox, as a single glyph.
/// Its ink box fills [`CHECKMARK_INK_RATIO`] of the side of `checkbox_rect` and is centered
/// in it.
///
/// TODO: No system font is guaranteed to have [`CHECKMARK_CHARACTER`]. If none has it, no
/// check mark is painted. The next step is to try an ordered list of characters (U+2714,
/// U+2713, U+221A) and use the first one that a fallback font can draw. In the longer term,
/// a small font with the check mark could be bundled.
pub(super) fn build_checkmark(
    builder: &mut DisplayListBuilder,
    state: &TraversalState,
    checkbox_rect: LayoutRect,
    style: &ComputedValues,
    color: ColorF,
) {
    let font_context = builder.font_context;
    let painter_id = builder.painter_id;
    let dppx = builder.device_pixel_ratio.get();
    let side = checkbox_rect.width();

    // Measure the glyph at a fixed reference size, to find the font size at which its ink box
    // has the wanted size.
    //
    // NOTE: This function looks up a font group twice, every time a checked checkbox is
    // painted. Both lookups hit the cache of the `FontContext` once a checkbox of the same size
    // has been painted. Each new size adds a font group and a WebRender font instance, which
    // are not reclaimed. The result could be cached per checkbox size if this shows up in
    // profiles.
    let reference_group = font_context.font_group_with_size(
        CHECKMARK_FONT_STYLE.clone(),
        Au::from_f32_px(CHECKMARK_REFERENCE_SIZE_PX),
    );
    let Some(reference_font) = reference_group.find_by_codepoint(
        font_context,
        CHECKMARK_CHARACTER,
        Some(CHECKMARK_PRESENTATION_SELECTOR),
        Language::UNKNOWN,
    ) else {
        debug!("No font found for the check mark of a checkbox.");
        return;
    };
    let Some(glyph) = reference_font.glyph_index(CHECKMARK_CHARACTER) else {
        debug!("The font for the check mark of a checkbox has no glyph for it.");
        return;
    };
    let reference_ink = reference_font.typographic_bounds(glyph);
    let reference_ink_side = reference_ink.size.width.max(reference_ink.size.height);
    if !reference_ink_side.is_finite() ||
        reference_ink_side < CHECKMARK_REFERENCE_SIZE_PX * CHECKMARK_MINIMUM_INK_RATIO
    {
        debug!("The glyph for the check mark of a checkbox is empty or too small.");
        return;
    }

    // Round the font size to whole device pixels. This limits the number of font sizes, and so
    // of WebRender font instances, that a changing checkbox size can create.
    let scale = CHECKMARK_INK_RATIO * side / reference_ink_side;
    let font_size_in_device_pixels = (CHECKMARK_REFERENCE_SIZE_PX * scale * dppx).round();
    if !font_size_in_device_pixels.is_finite() || font_size_in_device_pixels < 1.0 {
        return;
    }
    let font_size = Au::from_f32_px(font_size_in_device_pixels / dppx);

    // Look up the font at its final size and measure the ink box again, instead of scaling the
    // reference measurement. Scaling is not exact for fonts with bitmap strikes.
    let group = font_context.font_group_with_size(CHECKMARK_FONT_STYLE.clone(), font_size);
    let Some(font) = group.find_by_codepoint(
        font_context,
        CHECKMARK_CHARACTER,
        Some(CHECKMARK_PRESENTATION_SELECTOR),
        Language::UNKNOWN,
    ) else {
        debug!("No font found for the check mark of a checkbox.");
        return;
    };
    if *font.identifier() != *reference_font.identifier() ||
        font.glyph_index(CHECKMARK_CHARACTER) != Some(glyph)
    {
        debug!("The font for the check mark of a checkbox changed with its size.");
        return;
    }
    let ink = font.typographic_bounds(glyph);

    // The ink box is relative to the glyph's origin on the baseline, with the y axis pointing
    // up. Place the glyph so that the center of its ink box is the center of the checkbox.
    let center = checkbox_rect.center();
    let point = LayoutPoint::new(
        center.x - ink.size.width / 2.0 - ink.origin.x,
        center.y + ink.size.height / 2.0 + ink.origin.y,
    );

    let common = builder.common_properties(state, checkbox_rect, style);
    builder.wr().push_text(
        &common,
        checkbox_rect,
        &[GlyphInstance {
            index: glyph,
            point,
        }],
        font.key(painter_id, font_context),
        color,
        None,
    );
}
