//! Inline text construction and layout.

use blitz_traits::node_id::NodeId;
use kurbo::Rect;
use linebender_resource_handle::FontData;
use parlance::NormalizedCoord;

use super::{Marker, backend};
use style::properties::ComputedValues;

/// Maps DOM offsets in an inline formatting context to offsets in its layout text, and back.
pub type TextOffsetMap = parley_web::TextOffsetMap<NodeId>;

/// The backend's layout of an inline formatting context's lines.
type BackendLayout = backend::TextLayout;

/// A position in an inline root's laid-out text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlineTextHit {
    pub node_id: NodeId,
    pub byte_offset: usize,
}

/// A piece of an inline root's laid-out content, in logical order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineContent {
    /// Text of node `node_id`: the bytes `range` of the layout text. The node is the text node,
    /// or the element it is in, as the text backend maps the text.
    Text {
        node_id: NodeId,
        range: std::ops::Range<usize>,
    },
    /// An inline box.
    Box(NodeId),
}

/// An inline formatting context: the text backend's layout of its lines, and where Blitz put
/// them in the inline root's content box.
///
/// Its reads are the backend's [`TTextLayout`] reads, moved to be relative to the inline root's
/// content box, where the backend's are relative to the top of its lines.
#[derive(Clone, Debug, Default)]
pub struct TextLayout {
    /// The lines, as the text backend lays them out.
    pub backend: BackendLayout,
    /// How far `align-content` moves the line boxes down the content box, in CSS pixels.
    pub(crate) block_offset: f32,
    /// The offset (in CSS px) between the content box's unrounded and rounded positions.
    pub content_box_subpixel_offset: taffy::Point<f32>,
    /// The out-of-flow positions for which some inline span with an inline box below it is a
    /// containing block (as `SPAN_*_CB` flags). The inline root claims those boxes in its place.
    /// Set by each `RunMode::PerformLayout` run of inline layout.
    pub(crate) span_cb_flags: stylo_taffy::StyleFlags,
}

impl TextLayout {
    /// How far `align-content` moves the line boxes down the content box, in CSS pixels.
    #[inline]
    pub fn block_offset(&self) -> f32 {
        self.block_offset
    }

    /// Builds the content of each inline formatting context in `layouts` from the DOM: see
    /// [`TTextLayout::build_layouts`].
    pub(crate) fn build_layouts(
        cx: &mut backend::TextContext,
        content: &impl InlineContentSource,
        scale: f32,
        layouts: &mut [(NodeId, Box<Self>)],
    ) {
        let mut backends: Vec<_> = layouts
            .iter_mut()
            .map(|(node_id, layout)| (*node_id, &mut layout.backend))
            .collect();
        BackendLayout::build_layouts(cx, content, scale, &mut backends);
    }
}

impl TextLayout {
    #[inline]
    pub fn scale(&self) -> f32 {
        self.backend.scale()
    }

    #[inline]
    pub fn text(&self) -> &str {
        self.backend.text()
    }

    #[inline]
    pub fn text_len(&self) -> usize {
        self.backend.text_len()
    }

    pub fn selected_text(&self, start: usize, end: usize) -> impl Iterator<Item = &str> {
        self.backend.selected_text(start, end)
    }

    pub fn logical_content(&self) -> impl Iterator<Item = InlineContent> {
        self.backend.logical_content()
    }

    #[inline]
    pub fn source_offset(&self, node_id: NodeId, offset: usize) -> Option<usize> {
        self.backend.source_offset(node_id, offset)
    }

    pub fn first_baseline(&self) -> Option<f32> {
        Some(self.backend.first_baseline()? + self.block_offset)
    }

    pub fn hit_test(&self, x: f32, y: f32, exact: bool) -> Option<InlineTextHit> {
        self.backend.hit_test(x, y - self.block_offset, exact)
    }

    pub fn for_each_selection_rect(&self, start: usize, end: usize, f: impl FnMut(Rect)) {
        self.backend.for_each_selection_rect(start, end, f);
    }

    pub fn fragment_rects(
        &self,
        origin: taffy::Point<f32>,
        in_target: impl Fn(NodeId) -> bool,
    ) -> impl Iterator<Item = taffy::Rect<f32>> {
        let origin = taffy::Point {
            x: origin.x,
            y: origin.y + self.block_offset,
        };
        self.backend.fragment_rects(origin, in_target)
    }

    pub fn debug_print(&self) {
        self.backend.debug_print();
    }
}

/// An inline formatting context's lines, as a text backend lays them out and reads them back.
///
/// Positions in the layout's text are byte offsets into the backend's laid-out text, which
/// [`text_len`](Self::text_len) bounds; [`source_offset`](Self::source_offset) maps a node's own
/// offsets into it where the backend can.
pub trait TTextLayout: Default + Clone + std::fmt::Debug {
    /// What the layout is built with: the document's text context.
    type Context: super::TTextContext;

    /// Device pixels per CSS pixel that the layout was built at.
    fn scale(&self) -> f32;

    /// The laid-out text, which the layout's byte offsets index.
    fn text(&self) -> &str;

    /// The byte length of the laid-out text.
    fn text_len(&self) -> usize;

    /// The text between byte offsets `start` and `end`, as it is copied, in the pieces of the
    /// laid-out text it is made of. Nothing where the range is not within the text.
    fn selected_text(&self, start: usize, end: usize) -> impl Iterator<Item = &str>;

    /// The laid-out text and inline boxes in logical order, as the lines place them, read as it
    /// is walked. Each stretch of text one node holds comes as one item, whose range indexes
    /// [`text`](Self::text), and each inline box comes once.
    fn logical_content(&self) -> impl Iterator<Item = InlineContent>;

    /// Where byte `offset` of node `node_id`'s source falls in the laid-out text: of a text node's
    /// content, or 0 and 1 for before and after an inline box or `<br>`. `None` where the layout
    /// holds none of that node.
    fn source_offset(&self, node_id: NodeId, offset: usize) -> Option<usize>;

    /// The baseline of the first line, in CSS pixels below the top of the inline root's content
    /// box (of the lines, for a backend's layout), or `None` where the layout has no lines.
    fn first_baseline(&self) -> Option<f32>;

    /// The text position at physical CSS-pixel coordinates relative to the inline root's content
    /// box (to the top of the lines, for a backend's layout). `exact` requires the point to be
    /// within a line and its text.
    fn hit_test(&self, x: f32, y: f32, exact: bool) -> Option<InlineTextHit>;

    /// Calls `f` with each rectangle that highlights the text between `start` and `end`, in
    /// device pixels relative to the top of the lines: the inline root's content box moved down
    /// by [`TextLayout::block_offset`].
    fn for_each_selection_rect(&self, start: usize, end: usize, f: impl FnMut(Rect));

    /// The boxes `node`, a non-atomic inline element inside the inline root `root`, has on each
    /// line, first line first, in CSS pixels relative to `root`'s border box (moved down to the
    /// top of the lines, for a backend's layout), computed as they are walked.
    fn fragment_rects(
        &self,
        origin: taffy::Point<f32>,
        in_target: impl Fn(NodeId) -> bool,
    ) -> impl Iterator<Item = taffy::Rect<f32>>;

    /// The lines as they are painted, first line first, with their glyph runs in visual order.
    fn lines(
        &self,
    ) -> impl Iterator<
        Item = TextLine<
            impl Iterator<Item = GlyphRun<'_, impl Iterator<Item = Glyph> + Clone>> + Clone,
        >,
    >;

    /// Prints the layout's lines and what they hold, for debugging.
    fn debug_print(&self);

    /// Builds the content of each inline formatting context in `layouts`, rooted at its node, from
    /// the DOM. This is the deferred, possibly parallel, part of box construction.
    fn build_layouts(
        cx: &mut Self::Context,
        content: &impl InlineContentSource,
        scale: f32,
        layouts: &mut [(NodeId, &mut Self)],
    );

    /// Whether the content holds no text and no inline boxes.
    fn is_empty(&self) -> bool;

    /// Gives the inline boxes the sizes Taffy measured them at, in content order, and readies the
    /// lines of `style`, the inline root's computed style, to be broken. `text-indent` percentages
    /// count as zero until the lines are broken, and are then of the width they are broken in.
    fn prepare(&mut self, sizes: &[BoxMeasure], style: Option<&ComputedValues>);

    /// Returns the content's min-content and max-content widths, in CSS pixels, with its
    /// floats: the widest of them is as wide as the content gets at min-content, and at
    /// max-content each paragraph is as wide as its text and the floats anchored in it.
    fn content_widths(&mut self) -> ContentWidths;

    /// Breaks the content into lines `width` CSS pixels wide, or as narrow as `exclusions`
    /// leaves them, placing each float into it as a line reaches it, and aligns them as `style`,
    /// the inline root's computed style, says. `padding_border` is the CSS pixels of padding
    /// and border beside the lines, which scales how far content sized to fit exactly may round
    /// past `width` without wrapping.
    fn break_lines(
        &mut self,
        width: f32,
        padding_border: f32,
        style: Option<&ComputedValues>,
        exclusions: &mut impl LineExclusions,
    );

    /// Returns how far the lines reach and where their baselines are, in CSS pixels from the
    /// content box's top.
    fn extent(&self) -> LinesExtent;

    /// Returns where the lines put each inline box, in the order they are on the lines.
    fn placements(&self) -> impl Iterator<Item = Placement>;
}

/// What an element pushed as an inline span is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    /// A non-atomic inline box.
    Span,
    /// A `display: contents` element, which has no box but whose children inherit from it.
    Contents,
    /// A ruby container, `<ruby>`. A span to a backend that does not set ruby.
    Ruby,
    /// A ruby annotation, `<rt>` or an `<rtc>` holding no `<rt>`. `in_container` where it is an
    /// `<rt>` inside an `<rtc>`. A span to a backend that does not set ruby.
    Annotation { in_container: bool },
    /// An annotation container, `<rtc>`, that holds `<rt>`s of its own, each an annotation. A
    /// span to a backend that does not set ruby.
    AnnotationContainer,
}

/// What a box pushed whole into the content of an inline formatting context is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineBoxKind {
    /// An atomic inline, which Taffy lays out and the lines place.
    Atomic,
    /// A float, which the lines flow around.
    Float,
    /// An absolutely positioned box, whose static position the lines find.
    Absolute,
}

/// The content of one inline formatting context as a text backend builds it, pushed in content
/// order by the walk of the DOM that Blitz runs for every backend.
///
/// Every span pushed is popped.
pub trait InlineBuilder {
    /// Pushes the marker of a list item whose marker is inside it, before its content.
    fn push_marker(&mut self, marker: &Marker);

    /// Opens a span for the element `node`, set in its computed style `style`.
    fn push_span(&mut self, node: NodeId, style: &ComputedValues, kind: SpanKind);

    /// Closes the span opened last, which was opened as `kind`.
    fn pop_span(&mut self, kind: SpanKind);

    /// Pushes the text of text node `node` as the DOM holds it, set in its parent's computed
    /// style `style`. The backend applies `text-transform`.
    fn push_text(&mut self, node: NodeId, text: &str, style: Option<&ComputedValues>);

    /// Pushes the element `node`, set in its computed style `style`, as a box of its own.
    fn push_inline_box(&mut self, node: NodeId, style: &ComputedValues, kind: InlineBoxKind);

    /// Pushes the forced line break of the `<br>` element `node`, set in `style`.
    fn push_line_break(&mut self, node: NodeId, style: &ComputedValues);

    /// Pushes the line break opportunity of the `<wbr>` element `node`, which contributes
    /// nothing else: its pseudo-elements are not pushed.
    fn push_break_opportunity(&mut self, node: NodeId);
}

/// Where the content of inline formatting contexts comes from: the walk of the DOM that Blitz
/// runs for every backend.
pub trait InlineContentSource: Sync {
    /// Calls `f` with the computed style the text of the inline formatting context rooted at
    /// `root` is set in, where it has one.
    fn with_root_style<R>(&self, root: NodeId, f: impl FnOnce(Option<&ComputedValues>) -> R) -> R;

    /// Pushes the content of the inline formatting context rooted at `root` into `builder`.
    fn push_content(&self, root: NodeId, builder: &mut impl InlineBuilder);
}

/// An atomic inline or a float as Taffy measured it, which the lines are broken with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxMeasure {
    /// The box's node.
    pub node: NodeId,
    /// Its border box, in CSS pixels.
    pub size: taffy::Size<f32>,
    /// Its margins, in CSS pixels.
    pub margin: taffy::Rect<f32>,
    /// Its baseline down from its border box's top, in CSS pixels, where it has one.
    pub baseline: Option<f32>,
    /// The side it floats to, where it is a float.
    pub float: Option<FloatSide>,
    /// The sides it clears, where it is a float.
    pub clear: FloatClear,
}

/// The min-content and max-content widths of an inline formatting context's content.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ContentWidths {
    /// The min-content width of the text and atomic inlines, without the floats.
    pub min: f32,
    /// The max-content width, with the floats.
    pub max: f32,
    /// The widest float's margin box.
    pub float_min: f32,
}

/// How far an inline formatting context's lines reach, and where their baselines are, in device
/// pixels from the content box's top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinesExtent {
    /// How far down the line boxes reach.
    pub height: f32,
    /// How far along the longest line reaches.
    pub width: f32,
    /// The first line's baseline, where there is a line.
    pub first_baseline: Option<f32>,
    /// The last line's baseline, where there is a line.
    pub last_baseline: Option<f32>,
}

/// Where the lines put an inline box, in CSS pixels from the content box's top left. Its style
/// says which of the positions apply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The box's node.
    pub node: NodeId,
    /// Where an atomic inline's margin box's left edge is, or where an inline-level absolutely
    /// positioned box would have been along its line.
    pub x: f32,
    /// Where an atomic inline's margin box's top edge is.
    pub top: f32,
    /// Where the line the box is on reaches from and to.
    pub line_top: f32,
    pub line_bottom: f32,
    /// Where a block-level absolutely positioned box would have started.
    pub block_start: f32,
}

/// The side of the block a float goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatSide {
    Left,
    Right,
}

/// The sides whose earlier floats a float goes below: its `clear`.
#[cfg_attr(not(feature = "floats"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FloatClear {
    #[default]
    None,
    Left,
    Right,
    Both,
}

/// A float the lines reached, to be placed: its margin box's size and the line's top, in CSS
/// pixels.
#[cfg_attr(not(feature = "floats"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatRequest {
    /// The key the content holds the float by.
    pub key: u64,
    pub side: FloatSide,
    pub clear: FloatClear,
    pub inline_size: f32,
    pub block_size: f32,
    /// The top of the line that reached it, which it goes no higher than.
    pub block_start: f32,
}

/// Where a float was placed: its margin box, in CSS pixels from the content box's top left.
#[cfg_attr(not(feature = "floats"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedFloat {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// The floats an inline formatting context's lines flow around, which also places the floats its
/// text reaches. Positions are in CSS pixels from the content box's top left.
#[cfg_attr(not(feature = "floats"), allow(dead_code))]
pub trait LineExclusions {
    /// Returns the room floats leave a line `height` tall whose top is at or below `top`, among the
    /// slots `search` allows.
    fn slot(&self, top: f32, height: f32, search: SlotSearch) -> LineSlot;

    /// Places a float, which later slots account for, and returns where it went.
    fn place(&mut self, float: FloatRequest) -> PlacedFloat;
}

/// Which slots [`LineExclusions::slot`] looks in.
#[cfg_attr(not(feature = "floats"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotSearch {
    /// The first slot the line fits beside the floats in.
    Any,
    /// The first slot below the floats beside the slot whose [`LineSlot::segment`] this is.
    After(usize),
    /// Below all the floats.
    BelowFloats,
}

/// No floats: every line has the full width. What the lines are broken with where Blitz is built
/// without float layout.
#[cfg_attr(feature = "floats", allow(dead_code))]
pub(crate) struct NoLineExclusions;

impl LineExclusions for NoLineExclusions {
    fn slot(&self, top: f32, _height: f32, _search: SlotSearch) -> LineSlot {
        LineSlot {
            top,
            left: 0.0,
            width: f32::INFINITY,
            height: f32::INFINITY,
            segment: None,
        }
    }

    fn place(&mut self, float: FloatRequest) -> PlacedFloat {
        PlacedFloat {
            left: 0.0,
            right: float.inline_size,
            top: float.block_start,
            bottom: float.block_start + float.block_size,
        }
    }
}

/// `exclusions`, which measures in CSS pixels, asked by a backend that breaks lines in device
/// pixels: every question and answer is scaled on the way through.
pub(crate) struct DeviceExclusions<'a, E> {
    pub(crate) exclusions: &'a mut E,
    /// Device pixels a CSS pixel.
    pub(crate) scale: f32,
}

impl<E: LineExclusions> LineExclusions for DeviceExclusions<'_, E> {
    fn slot(&self, top: f32, height: f32, search: SlotSearch) -> LineSlot {
        let scale = self.scale;
        let slot = self.exclusions.slot(top / scale, height / scale, search);
        LineSlot {
            top: slot.top * scale,
            left: slot.left * scale,
            width: slot.width * scale,
            height: slot.height * scale,
            segment: slot.segment,
        }
    }

    fn place(&mut self, float: FloatRequest) -> PlacedFloat {
        let scale = self.scale;
        let placed = self.exclusions.place(FloatRequest {
            inline_size: float.inline_size / scale,
            block_size: float.block_size / scale,
            block_start: float.block_start / scale,
            ..float
        });
        PlacedFloat {
            left: placed.left * scale,
            right: placed.left * scale + float.inline_size,
            top: placed.top * scale,
            bottom: placed.top * scale + float.block_size,
        }
    }
}

/// The room a line has beside the floats, in CSS pixels from the content box's top left.
#[cfg_attr(not(feature = "floats"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineSlot {
    pub top: f32,
    pub left: f32,
    /// As wide as the lines are, or wider, where no float is beside it.
    pub width: f32,
    pub height: f32,
    /// The stretch of floats the slot is beside, where any is.
    pub segment: Option<usize>,
}

/// A line of laid-out text, as it is painted. Its lengths are in device pixels from the top of
/// the lines.
#[derive(Clone, Debug)]
pub struct TextLine<R> {
    /// The line's baseline.
    pub baseline: f32,
    /// The top of the line box.
    pub block_min: f32,
    /// The bottom of the line box.
    pub block_max: f32,
    /// The line's glyph runs, in visual order.
    pub runs: R,
}

/// A run of glyphs in one font, set in one node's style. Its lengths are in device pixels from
/// the top-left of the lines.
#[derive(Clone, Debug)]
pub struct GlyphRun<'a, G> {
    /// The node whose style the run is set in: the innermost inline element or text node.
    pub node_id: NodeId,
    /// The font face the glyphs are in.
    pub font: &'a FontData,
    /// The font size, in device pixels.
    pub font_size: f32,
    /// The font's normalized variation coordinates.
    pub normalized_coords: &'a [NormalizedCoord],
    /// The angle in degrees of a synthesized oblique, where the font has no italic.
    pub skew: Option<f32>,
    /// Where the run starts on the line.
    pub offset: f32,
    /// The run's advance.
    pub advance: f32,
    /// The run's own baseline, shifted by `vertical-align`.
    pub baseline: f32,
    /// The font's metrics at the run's size.
    pub metrics: GlyphRunMetrics,
    /// Whether the run is text an input method is composing, which is underlined.
    pub composing: bool,
    /// The glyphs, positioned on the line.
    pub glyphs: G,
}

/// A font's metrics at a glyph run's size, in device pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct GlyphRunMetrics {
    /// The ascent above the baseline.
    pub ascent: f32,
    /// The descent below the baseline.
    pub descent: f32,
    /// The underline's offset above the baseline (negative is below).
    pub underline_offset: f32,
    /// The underline's thickness.
    pub underline_size: f32,
    /// The strikethrough's thickness.
    pub strikethrough_size: f32,
}

/// A glyph positioned on a line.
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    /// The glyph's id in its font.
    pub id: u32,
    /// The glyph's origin.
    pub x: f32,
    /// The glyph's baseline.
    pub y: f32,
}
