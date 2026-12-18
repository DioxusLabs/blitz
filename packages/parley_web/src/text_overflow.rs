//! CSS `text-overflow`: which lines overflow their box, the shaped marker, and where to cut a
//! line and place the marker for the current scroll offset.

use parley::{
    Brush, Cluster, FontContext, FontData, Glyph, Layout, LayoutContext, Line,
    PositionedLayoutItem, Run, TextStyle,
};

const EPSILON: f32 = 0.01;

/// How far content may extend past the line box before it counts as overflowing, in layout units.
pub const OVERFLOW_SLACK: f32 = 0.5;

/// A shaped run of an overflow marker. Font fallback can produce more than one run.
#[derive(Clone, Debug)]
pub struct MarkerRun {
    /// Font used to draw the glyphs.
    pub font: FontData,
    /// Font size in layout units.
    pub font_size: f32,
    /// Normalized variation coordinates for the font instance, as signed 2.14 fixed-point values.
    pub normalized_coords: Vec<i16>,
    /// Synthetic oblique angle in degrees, if any.
    pub skew: Option<f32>,
    /// Glyphs positioned relative to the marker's left edge and baseline, in layout units.
    pub glyphs: Vec<Glyph>,
}

/// Shaped overflow marker, shared by all overflowing lines of a block.
///
/// Shape it using the block container's style, not the style of the text being cut, and
/// draw it at the overflowing line's baseline.
#[derive(Clone, Debug)]
pub struct Marker<B: Brush> {
    /// Runs in visual order, from left to right.
    pub runs: Vec<MarkerRun>,
    /// Total marker advance in layout units.
    pub advance: f32,
    /// Brush used to paint all marker runs.
    pub brush: B,
}

impl<B: Brush> Marker<B> {
    /// Shapes a marker string (such as `"…"`) using the block container's style.
    ///
    /// Use the same scale and quantization as the content layout. The marker uses only the
    /// first line of the shaped text, without soft wrapping. Returns `None` if it has no glyphs.
    pub fn shape(
        font_cx: &mut FontContext,
        layout_cx: &mut LayoutContext<B>,
        style: &TextStyle<'_, '_, B>,
        scale: f32,
        quantize: bool,
        text: &str,
    ) -> Option<Self> {
        let mut builder = layout_cx.tree_builder(font_cx, scale, quantize, style);
        builder.push_text(text);
        let (mut layout, _) = builder.build();
        layout.break_all_lines(None);
        Self::from_layout(&layout, style.brush.clone())
    }

    /// Extracts a marker from the first line of an already shaped and line-broken text layout.
    ///
    /// The layout should contain only marker text, not inline boxes. Returns `None` if there is
    /// no first line or it has no glyphs. The supplied brush overrides the layout's brushes.
    pub fn from_layout(layout: &Layout<B>, brush: B) -> Option<Self> {
        let line = layout.get(0)?;
        let metrics = line.metrics();
        let left = line_left(&line);
        let mut runs = Vec::new();
        for item in line.items() {
            if let PositionedLayoutItem::GlyphRun(run) = item {
                let glyphs = run
                    .positioned_glyphs()
                    .map(|mut glyph| {
                        glyph.x -= left;
                        glyph.y -= metrics.baseline;
                        glyph
                    })
                    .collect();
                runs.push(MarkerRun {
                    font: run.run().font().clone(),
                    font_size: run.run().font_size(),
                    normalized_coords: run
                        .run()
                        .normalized_coords()
                        .iter()
                        .map(|coord| coord.to_bits())
                        .collect(),
                    skew: run.run().synthesis().skew(),
                    glyphs,
                });
            }
        }
        (!runs.is_empty()).then_some(Self {
            runs,
            advance: metrics.advance,
            brush,
        })
    }
}

/// A line whose content extends beyond its line box on the inline-end side.
#[derive(Clone, Debug)]
pub struct TruncatedLine {
    /// Index in the content layout.
    pub line_index: usize,
    /// Inline-end edge of the content, excluding hanging whitespace, in unscrolled layout units.
    pub end: f32,
    /// The line's baseline in layout units, before any span-specific vertical alignment.
    pub baseline: f32,
}

/// Overflow information computed after layout and reused when painting or scrolling.
///
/// Callers choose when to use a marker (rather than just clipping) and supply the actual clip.
/// The marker always goes on the inline-end side: right for LTR paragraphs and left for RTL.
#[derive(Clone, Debug)]
pub struct TextOverflowLayout<B: Brush> {
    /// Width of the clipping box in layout units, also passed to [`overflowing_lines`].
    pub max_width: f32,
    /// Whether the content layout's paragraph direction is right-to-left.
    pub is_rtl: bool,
    /// Marker to paint at the cut.
    pub marker: Marker<B>,
    /// Overflowing lines from [`overflowing_lines`], sorted by line index.
    pub lines: Vec<TruncatedLine>,
}

impl<B: Brush> TextOverflowLayout<B> {
    /// Returns overflow information for the given line index, if the line overflows.
    pub fn line(&self, index: usize) -> Option<&TruncatedLine> {
        self.lines
            .binary_search_by_key(&index, |line| line.line_index)
            .ok()
            .map(|index| &self.lines[index])
    }

    /// Resolves the paint cut for the matching line of the original layout; see [`resolve`].
    pub fn resolve(
        &self,
        layout: &Layout<B>,
        truncated: &TruncatedLine,
        line: &Line<'_, B>,
        scroll_x: f32,
    ) -> Option<Cut> {
        resolve(self, layout, truncated, line, scroll_x)
    }
}

/// The position of the cut and marker, in unscrolled layout units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// Edge of the last kept atom; content past this edge towards inline-end is hidden.
    pub cut_x: f32,
    /// The marker's left edge, at the cut for LTR or one marker advance to its left for RTL.
    pub marker_x: f32,
    /// Whether this cut hides content to its left rather than its right.
    pub is_rtl: bool,
}

impl Cut {
    /// Whether any of the left-to-right range `start..end` extends past the cut.
    pub fn hides(&self, start: f32, end: f32) -> bool {
        if self.is_rtl {
            start < self.cut_x - EPSILON
        } else {
            end > self.cut_x + EPSILON
        }
    }

    /// The part of the left-to-right range `start..end` on the kept side, if nonempty.
    pub fn clamp(&self, start: f32, end: f32) -> Option<(f32, f32)> {
        let (start, end) = if self.is_rtl {
            (start.max(self.cut_x), end)
        } else {
            (start, end.min(self.cut_x))
        };
        (start < end).then_some((start, end))
    }
}

fn line_bounds<B: Brush>(line: &Line<'_, B>, max_width: f32) -> (f32, f32) {
    let metrics = line.metrics();
    (
        metrics.inline_min_coord.max(0.0),
        metrics.inline_max_coord.min(max_width),
    )
}

fn line_left<B: Brush>(line: &Line<'_, B>) -> f32 {
    let metrics = line.metrics();
    metrics.inline_min_coord + metrics.offset
}

/// Finds lines that extend past the inline-end edge of their line box, excluding hanging whitespace.
///
/// Run this after the content layout has been line-broken and aligned for the clipping box.
/// `max_width` is the clipping box's width in layout units; floats can narrow individual lines.
/// Lines are returned in layout order.
pub fn overflowing_lines<B: Brush>(layout: &Layout<B>, max_width: f32) -> Vec<TruncatedLine> {
    let is_rtl = layout.is_rtl();
    let mut lines = Vec::new();
    for (line_index, line) in layout.lines().enumerate() {
        let metrics = line.metrics();
        let (min, max) = line_bounds(&line, max_width);
        let left = line_left(&line);
        let (end, overflows) = if is_rtl {
            let end = left + metrics.hanging_advance;
            (end, end < min - OVERFLOW_SLACK)
        } else {
            let end = left + metrics.advance - metrics.hanging_advance;
            (end, end > max + OVERFLOW_SLACK)
        };
        if overflows && line.items().next().is_some() {
            lines.push(TruncatedLine {
                line_index,
                end,
                baseline: metrics.baseline,
            });
        }
    }
    lines
}

/// Resolves the cut for the given horizontal scroll offset, in layout units.
///
/// Pass the same layout used by [`overflowing_lines`] and the line at `truncated.line_index`.
/// The view starts at `scroll_x` in layout coordinates (negative when scrolled left in RTL).
/// Returns `None` if the inline-end of the content is already in view or no content is in view.
///
/// The cut keeps as many whole atoms (grapheme clusters, ligatures, and inline boxes) as fit
/// before the marker. The first atom in view is kept even if it or the marker must be clipped.
pub fn resolve<B: Brush>(
    overflow: &TextOverflowLayout<B>,
    layout: &Layout<B>,
    truncated: &TruncatedLine,
    line: &Line<'_, B>,
    scroll_x: f32,
) -> Option<Cut> {
    let (line_min, line_max) = line_bounds(line, overflow.max_width);
    let mut start = scroll_x;
    let mut end = scroll_x + overflow.max_width;
    if line_min > EPSILON || line_max < overflow.max_width - EPSILON {
        start = start.max(line_min);
        end = end.min(line_max);
    }
    if end <= start
        || if overflow.is_rtl {
            truncated.end >= start - OVERFLOW_SLACK
        } else {
            truncated.end <= end + OVERFLOW_SLACK
        }
    {
        return None;
    }

    let advance = overflow.marker.advance;
    let mut first = None;
    let mut fitting = None;
    if overflow.is_rtl {
        let limit = start + advance;
        for_each_atom_in_view(layout, line, start, end, |left, _| {
            first = Some(first.map_or(left, |x: f32| x.max(left)));
            if left >= limit - EPSILON {
                fitting = Some(fitting.map_or(left, |x: f32| x.min(left)));
            }
        });
    } else {
        let limit = end - advance;
        for_each_atom_in_view(layout, line, start, end, |_, right| {
            first = Some(first.map_or(right, |x: f32| x.min(right)));
            if right <= limit + EPSILON {
                fitting = Some(fitting.map_or(right, |x: f32| x.max(right)));
            }
        });
    }
    let cut_x = fitting.or(first)?;
    Some(Cut {
        cut_x,
        marker_x: if overflow.is_rtl {
            cut_x - advance
        } else {
            cut_x
        },
        is_rtl: overflow.is_rtl,
    })
}

fn for_each_atom_in_view<'a, B: Brush>(
    layout: &'a Layout<B>,
    line: &Line<'a, B>,
    view_start: f32,
    view_end: f32,
    mut visit: impl FnMut(f32, f32),
) {
    let mut run_start = line_left(line);
    // Walk shaping runs rather than paint runs: a shaping run may contain several styled
    // glyph runs and inline object replacement clusters. The latter each form one atom.
    for run in line.runs() {
        if run_start >= view_end {
            break;
        }
        let run_end = run_start + run.advance();
        if run_end > view_start {
            let mut visit = |left, right| {
                if right > view_start && left < view_end && right > left {
                    visit(left, right);
                }
            };
            // Start at the end with less content outside the view.
            let from_end = view_start - run_start > (run_end - view_end).max(0.0);
            if !from_end || !walk_run_from_end(layout, &run, run_end, view_start, &mut visit) {
                walk_clusters(
                    run.visual_clusters(),
                    !run.is_rtl(),
                    run_start,
                    1.0,
                    |left, right| {
                        visit(left, right);
                        right < view_end
                    },
                );
            }
        }
        run_start = run_end;
    }
}

fn walk_run_from_end<'a, B: Brush>(
    layout: &'a Layout<B>,
    run: &Run<'a, B>,
    run_end: f32,
    view_start: f32,
    visit: &mut impl FnMut(f32, f32),
) -> bool {
    let visit = |left, right| {
        visit(left, right);
        left > view_start
    };
    if run.is_rtl() {
        walk_clusters(run.clusters(), true, run_end, -1.0, visit);
        return true;
    }
    // Parley has no public reverse iterator for LTR runs. Step back from the last cluster.
    let Some(last_byte) = run.text_range().end.checked_sub(1) else {
        return false;
    };
    let Some(last) = Cluster::from_byte_index(layout, last_byte) else {
        return false;
    };
    let path = last.path();
    if path.run_index() != run.index() || last.is_rtl() {
        return false;
    }
    let clusters = std::iter::successors(Some(last), |cluster| {
        cluster.previous_visual().filter(|previous| {
            let previous = previous.path();
            previous.line_index() == path.line_index() && previous.run_index() == path.run_index()
        })
    });
    walk_clusters(clusters, false, run_end, -1.0, visit);
    true
}

fn walk_clusters<'a, B: Brush + 'a>(
    clusters: impl Iterator<Item = Cluster<'a, B>>,
    logical: bool,
    origin: f32,
    step: f32,
    mut visit: impl FnMut(f32, f32) -> bool,
) {
    let mut x = origin;
    let mut atom_edge = origin;
    let mut clusters = clusters.peekable();
    while let Some(cluster) = clusters.next() {
        x += step * cluster.advance();
        let splits_ligature = match clusters.peek() {
            Some(next) if logical => next.is_ligature_continuation(),
            Some(_) => cluster.is_ligature_continuation(),
            None => false,
        };
        if !splits_ligature {
            if !visit(atom_edge.min(x), atom_edge.max(x)) {
                return;
            }
            atom_edge = x;
        }
    }
}
