//! Choosing the image of an `<img>` from its `srcset`, `sizes` and `src` attributes.
//!
//! <https://html.spec.whatwg.org/multipage/images.html#select-an-image-source>

use crate::BaseDocument;
use crate::layout::damage::ALL_DAMAGE;
use crate::node::ElementData;
use blitz_traits::node_id::NodeId;
use cssparser::Parser;
use markup5ever::local_name;
use style::stylesheets::CssRuleType;
use style::values::specified::source_size_list::SourceSizeList;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ImageSource {
    /// The URL as written in the attribute
    pub(crate) url: String,
    /// Image pixels per CSS pixel. Divides the natural size of the image.
    pub(crate) density: f32,
}

/// The state of an `<img>` with a `srcset`
#[derive(Debug)]
pub(crate) struct ResponsiveImage {
    /// The source that was loaded last, or is loading
    source: ImageSource,
    /// Whether the element shows `source`. If not, it is loading or has failed.
    is_shown: bool,
    /// The density of the image that the element shows
    shown_density: f32,
    /// Whether `source` replaces an image that was shown, because the screen changed. The
    /// element then keeps that image if the new one fails.
    is_replacement: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Descriptor {
    Density(f32),
    Width(u32),
}

/// Parse a `srcset` attribute. Candidates with invalid descriptors are left out.
///
/// <https://html.spec.whatwg.org/multipage/images.html#parse-a-srcset-attribute>
fn parse_srcset(srcset: &str) -> Vec<(&str, Descriptor)> {
    let mut candidates = Vec::new();
    let mut rest = srcset;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            return candidates;
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (url, after_url) = rest.split_at(end);
        // A comma right after the URL ends the candidate. Other commas belong to the URL.
        if url.ends_with(',') {
            candidates.push((url.trim_end_matches(','), Descriptor::Density(1.0)));
            rest = after_url;
            continue;
        }
        let end = descriptors_end(after_url);
        if let Some(descriptor) = parse_descriptors(&after_url[..end]) {
            candidates.push((url, descriptor));
        }
        rest = &after_url[end..];
    }
}

/// The position of the comma that ends the descriptors. A comma in parentheses does not.
fn descriptors_end(text: &str) -> usize {
    let mut in_parentheses = false;
    text.find(|c| {
        match c {
            '(' => in_parentheses = true,
            ')' => in_parentheses = false,
            _ => {}
        }
        c == ',' && !in_parentheses
    })
    .unwrap_or(text.len())
}

fn parse_descriptors(text: &str) -> Option<Descriptor> {
    let (mut width, mut height, mut density) = (None, None, None);
    for descriptor in text.split_ascii_whitespace() {
        let (value, unit) = descriptor.split_at_checked(descriptor.len() - 1)?;
        match unit {
            "w" if width.is_none() => width = Some(parse_size(value)?),
            "h" if height.is_none() => height = Some(parse_size(value)?),
            "x" if density.is_none() => density = Some(parse_density(value)?),
            _ => return None,
        }
    }
    match (width, height, density) {
        (Some(width), _, None) => Some(Descriptor::Width(width)),
        (None, None, density) => Some(Descriptor::Density(density.unwrap_or(1.0))),
        _ => None,
    }
}

fn parse_size(value: &str) -> Option<u32> {
    let digits_only = value.bytes().all(|b| b.is_ascii_digit());
    let size = digits_only.then(|| value.parse().ok()).flatten()?;
    (size > 0).then_some(size)
}

fn parse_density(value: &str) -> Option<f32> {
    // Unlike `f32::from_str`, HTML allows no `+`, no trailing `.` and no names like `inf`
    let is_html_float = value.ends_with(|c: char| c.is_ascii_digit())
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
        && !value.starts_with('+');
    let density: f32 = is_html_float.then(|| value.parse().ok()).flatten()?;
    (density.is_finite() && density >= 0.0).then_some(density)
}

/// The candidate for a screen with `scale` device pixels per CSS pixel: the lowest density
/// that is enough, or else the highest one.
fn select(candidates: Vec<ImageSource>, scale: f32) -> Option<ImageSource> {
    // Source sizes are rounded to 1/60 pixel, which must not rule out an image that fits
    let scale = scale * 0.999;
    let mut best: Option<ImageSource> = None;
    for candidate in candidates {
        let better = best.as_ref().is_none_or(|best| {
            if best.density < scale {
                candidate.density > best.density
            } else {
                candidate.density >= scale && candidate.density < best.density
            }
        });
        if better {
            best = Some(candidate);
        }
    }
    best
}

impl ElementData {
    pub(crate) fn has_srcset(&self) -> bool {
        self.is_html_img() && self.attr(local_name!("srcset")).is_some()
    }
}

impl BaseDocument {
    /// Image pixels per CSS pixel of the image that an element shows. Only a `srcset` can
    /// make it different from 1.
    pub fn image_density(&self, node_id: NodeId) -> f32 {
        self.responsive_images
            .get(&node_id)
            .map(|image| image.shown_density)
            // `0x` is valid in a `srcset`, but gives no size
            .filter(|density| *density > 0.0)
            .unwrap_or(1.0)
    }

    /// The image source of an element for its attributes and the screen as they are now
    fn choose_image_source(&self, node_id: NodeId) -> Option<ImageSource> {
        let element = self.get_node(node_id)?.element_data()?;
        let src = element.image_source_attr();
        let Some(srcset) = element
            .attr(local_name!("srcset"))
            .filter(|_| element.has_srcset())
        else {
            let url = src?.to_string();
            return Some(ImageSource { url, density: 1.0 });
        };

        let mut candidates = parse_srcset(srcset);
        let has_width = candidates
            .iter()
            .any(|(_, descriptor)| matches!(descriptor, Descriptor::Width(_)));
        let has_1x = candidates
            .iter()
            .any(|(_, descriptor)| *descriptor == Descriptor::Density(1.0));
        if let Some(src) = src.filter(|src| !src.is_empty() && !has_width && !has_1x) {
            candidates.push((src, Descriptor::Density(1.0)));
        }

        let sizes = element.attr(local_name!("sizes")).unwrap_or("");
        let source_size = has_width.then(|| self.evaluate_sizes(sizes));
        let candidates = candidates
            .into_iter()
            .map(|(url, descriptor)| ImageSource {
                url: url.to_string(),
                density: match (descriptor, source_size) {
                    (Descriptor::Width(width), Some(size)) => width as f32 / size,
                    (Descriptor::Width(_), None) => 1.0,
                    (Descriptor::Density(density), _) => density,
                },
            })
            .collect();
        select(candidates, self.viewport().scale())
    }

    /// The width in CSS pixels that a `sizes` attribute gives for the current viewport
    fn evaluate_sizes(&self, sizes: &str) -> f32 {
        let context = self.stylo_parser_context(CssRuleType::Style);
        let list = SourceSizeList::parse(&context, &mut Parser::new(sizes));
        let size = list.evaluate(self.stylist.device(), self.stylist.quirks_mode());
        // Not zero, so that densities stay finite
        size.to_f32_px().max(0.001)
    }

    /// Choose the image source that an element has to load
    pub(crate) fn update_image_source(&mut self, node_id: NodeId) -> Option<ImageSource> {
        // Taken out first, so that the flush does not load an image for this element
        let previous = self.responsive_images.remove(&node_id);
        if !self.get_node(node_id)?.element_data()?.has_srcset() {
            return self.choose_image_source(node_id);
        }
        self.flush_pending_device_changes();

        let source = self.choose_image_source(node_id);
        if let Some(source) = source.clone() {
            let image = ResponsiveImage {
                source,
                is_shown: false,
                shown_density: previous.map_or(1.0, |image| image.shown_density),
                is_replacement: false,
            };
            self.responsive_images.insert(node_id, image);
        }
        source
    }

    /// The URL of the image that an element shows or is waiting for, as written in the
    /// attribute
    pub(crate) fn current_image_source(&self, node_id: NodeId) -> Option<&str> {
        match self.responsive_images.get(&node_id) {
            Some(image) => Some(&image.source.url),
            None => self.get_node(node_id)?.element_data()?.image_source_attr(),
        }
    }

    /// Note that an element now shows the image it was waiting for
    pub(crate) fn responsive_image_loaded(&mut self, node_id: NodeId) {
        if let Some(image) = self.responsive_images.get_mut(&node_id) {
            image.is_shown = true;
            image.shown_density = image.source.density;
        }
    }

    /// Whether a failed image leaves the one that an element shows in place
    pub(crate) fn keeps_image_on_failure(&self, node_id: NodeId) -> bool {
        self.responsive_images
            .get(&node_id)
            .is_some_and(|image| image.is_replacement)
    }

    /// After the screen changed, load another image for each `<img>` whose `srcset` has a
    /// better one for it
    pub(crate) fn update_responsive_images(&mut self) {
        let nodes: Vec<NodeId> = self
            .responsive_images
            .keys()
            .copied()
            .filter(|id| self.nodes[*id].flags.is_in_document())
            .collect();
        for node_id in nodes {
            let Some(source) = self.choose_image_source(node_id) else {
                continue;
            };
            let Some(image) = self.responsive_images.get_mut(&node_id) else {
                continue;
            };
            if image.source == source {
                continue;
            }
            let is_same_image = image.source.url == source.url;
            image.source = source.clone();
            if is_same_image {
                // Widths give another density for every size of the viewport
                if image.is_shown {
                    image.shown_density = source.density;
                    let node = &mut self.nodes[node_id];
                    node.clear_layout_cache();
                    node.insert_damage(ALL_DAMAGE);
                }
                continue;
            }
            image.is_replacement |= image.is_shown;
            image.is_shown = false;
            self.mutate().load_image_source(node_id, Some(&source.url));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Descriptor::{Density, Width};

    #[test]
    fn srcset_candidates() {
        assert_eq!(
            parse_srcset("a.png, b.png 2x,c.png 300w ,\n d.png 1.5x"),
            [
                ("a.png", Density(1.0)),
                ("b.png", Density(2.0)),
                ("c.png", Width(300)),
                ("d.png", Density(1.5)),
            ]
        );
        assert_eq!(parse_srcset(" , ,"), []);
    }

    #[test]
    fn srcset_urls_may_contain_commas() {
        assert_eq!(
            parse_srcset("data:image/png;base64,AAAA 2x, w_100,h_50/a.png 100w"),
            [
                ("data:image/png;base64,AAAA", Density(2.0)),
                ("w_100,h_50/a.png", Width(100)),
            ]
        );
    }

    #[test]
    fn srcset_skips_candidates_with_invalid_descriptors() {
        let invalid = "a 0w, b 1x 2x, c -1x, d 1.5w, e 5h, f 2y, g 1x 100w, h +1x, i infx, \
                       j foo(1x, 2x), k é, l 100w 50h";
        assert_eq!(parse_srcset(invalid), [("l", Width(100))]);
    }
}
