# parley_web

[![Crates.io](https://img.shields.io/crates/v/parley_web.svg)](https://crates.io/crates/parley_web)
[![Docs](https://docs.rs/parley_web/badge.svg)](https://docs.rs/parley_web)
[![License](https://img.shields.io/crates/l/parley_web)](#license)

CSS text processing for [Parley](https://github.com/linebender/parley): `text-transform`, `text-overflow`, white space collapsing, and a bidirectional map between offsets in source text nodes and offsets in laid out text.

## Overview

- **`InlineBuilder`** drives Parley's `StyleRunBuilder` from a tree of styled spans (`push_span`, `push_modified_span`, `pop_span`), pushing text nodes, generated text, line breaks, inline boxes, and floats. It applies CSS `text-transform`, collapses white space according to each span's `TextStyle`, and records a `TextOffsetMap` in a single pass.
- **`InlineBuilderScratch`** holds reusable buffers (the span stack and transformer scratch space) to avoid reallocating between inline formatting contexts.
- **`TextOffsetMap`** maps UTF-8 byte offsets between source text nodes (identified by `u64` ids) and the collapsed, transformed layout text.
- **`TextEditor`** wraps Parley's `PlainEditor` for form controls. The text and selection it reports are those of the field's value, and nothing else can reach the `PlainEditor` inside it. It can mask the value as a password field does, displaying one bullet per grapheme cluster.
- **`TextTransformer`** can also be used standalone to apply `CaseTransform` (`uppercase`, `lowercase`, `capitalize`, `math-auto`, `full-width`, `full-size-kana`) while reporting length-changing `TextChange`s.
- **`text_overflow::TextOverflowLayout`** combines the results of `text_overflow::overflowing_lines` with the ellipsis or custom string shaped by `text_overflow::shape_marker`. At paint time it resolves the cut and marker position on the inline-end edge for the current horizontal scroll offset, without changing the underlying layout.

## Example

```rust
use parley::{FontContext, Layout, LayoutContext, TextStyle, WhiteSpaceCollapse};
use parley_web::{CaseTransform, InlineBuilder, InlineBuilderScratch};

let mut font_cx = FontContext::new();
let mut layout_cx = LayoutContext::new();
let mut scratch = InlineBuilderScratch::default();

let root_style = TextStyle {
    white_space_collapse: WhiteSpaceCollapse::Collapse,
    ..TextStyle::default()
};

let runs = layout_cx.style_run_builder(&mut font_cx, 1.0, true);
let mut builder = InlineBuilder::new(runs, &mut scratch, root_style.clone(), CaseTransform::NONE, String::new());
builder.push_text(1u32, "hello  ");
builder.push_span(root_style, CaseTransform::NONE);
builder.push_text(2u32, " world ");
builder.pop_span();

let mut layout: Layout<()> = Layout::new();
let (text, offset_map) = builder.build_into(&mut layout);
assert_eq!(text, "hello world");
assert_eq!(offset_map.layout_offset(2, 1), Some(6));
```

## Features

- **`text-transform-icu`** *(enabled by default)*: Uses ICU4X (`icu_casemap`) for language-aware, Unicode-complete case and titlecase mapping in `text-transform`. When disabled, case mapping falls back to the Rust standard library.

## License

Dual-licensed under [MIT](https://github.com/dioxuslabs/blitz/blob/main/LICENSE-MIT) or [Apache-2.0](https://github.com/dioxuslabs/blitz/blob/main/LICENSE-APACHE), at your option.
