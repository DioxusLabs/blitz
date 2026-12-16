//! Resolve anchor-dependent used lengths without mutating computed CSS values.
use crate::convert;
use style::logical_geometry::{PhysicalAxis, PhysicalSide};
use style::values::DashedIdent;
use style::values::computed::position::AnchorSide;
use style::values::computed::{Inset, Length, LengthPercentage, Margin, MaxSize, Size};
use style::values::generics::length::AnchorSizeKeyword;

/// Geometry comes from the DOM/layout owner. None means an invalid reference,
/// which selects the authored fallback or invalidates the declaration.
pub trait AnchorResolver {
    fn inset(&self, name: &DashedIdent, side: &AnchorSide, property: PhysicalSide) -> Option<f32>;
    fn size(&self, name: &DashedIdent, size: AnchorSizeKeyword, axis: PhysicalAxis) -> Option<f32>;
}

fn axis(side: PhysicalSide) -> PhysicalAxis {
    match side {
        PhysicalSide::Left | PhysicalSide::Right => PhysicalAxis::Horizontal,
        PhysicalSide::Top | PhysicalSide::Bottom => PhysicalAxis::Vertical,
    }
}

/// A failed declaration uses its property initial value at the caller; it must
/// not silently fall back to an earlier cascaded declaration.
fn inset(value: &Inset, side: PhysicalSide, resolver: &impl AnchorResolver) -> Option<Inset> {
    Some(match value {
        Inset::AnchorFunction(f) => {
            let resolved = f
                .side
                .valid_for(side)
                .then(|| resolver.inset(&f.target_element.value, &f.side, side))
                .flatten();
            match resolved {
                Some(px) => Inset::LengthPercentage(LengthPercentage::new_length(Length::new(px))),
                None => inset(f.fallback.as_ref()?, side, resolver)?,
            }
        }
        Inset::AnchorSizeFunction(f) => {
            match resolver.size(&f.target_element.value, f.size, axis(side)) {
                Some(px) => Inset::LengthPercentage(LengthPercentage::new_length(Length::new(px))),
                None => inset(f.fallback.as_ref()?, side, resolver)?,
            }
        }
        Inset::AnchorContainingCalcFunction(_) => return None,
        _ => value.clone(),
    })
}

fn margin(
    value: &Margin,
    property_axis: PhysicalAxis,
    resolver: &impl AnchorResolver,
) -> Option<Margin> {
    Some(match value {
        Margin::AnchorSizeFunction(f) => {
            match resolver.size(&f.target_element.value, f.size, property_axis) {
                Some(px) => Margin::LengthPercentage(LengthPercentage::new_length(Length::new(px))),
                None => margin(f.fallback.as_ref()?, property_axis, resolver)?,
            }
        }
        Margin::AnchorContainingCalcFunction(_) => return None,
        _ => value.clone(),
    })
}

fn size(value: &Size, property_axis: PhysicalAxis, resolver: &impl AnchorResolver) -> Option<Size> {
    Some(match value {
        Size::AnchorSizeFunction(f) => {
            match resolver.size(&f.target_element.value, f.size, property_axis) {
                Some(px) => Size::LengthPercentage(style::values::generics::NonNegative(
                    LengthPercentage::new_length(Length::new(px.max(0.0))),
                )),
                None => size(f.fallback.as_ref()?, property_axis, resolver)?,
            }
        }
        Size::AnchorContainingCalcFunction(_) => return None,
        _ => value.clone(),
    })
}

fn max_size(
    value: &MaxSize,
    property_axis: PhysicalAxis,
    resolver: &impl AnchorResolver,
) -> Option<MaxSize> {
    Some(match value {
        MaxSize::AnchorSizeFunction(f) => {
            match resolver.size(&f.target_element.value, f.size, property_axis) {
                Some(px) => MaxSize::LengthPercentage(style::values::generics::NonNegative(
                    LengthPercentage::new_length(Length::new(px.max(0.0))),
                )),
                None => max_size(f.fallback.as_ref()?, property_axis, resolver)?,
            }
        }
        MaxSize::AnchorContainingCalcFunction(_) => return None,
        _ => value.clone(),
    })
}

/// Keep resolved lengths alive while Taffy reads the out-of-flow style.
pub struct AnchorUsedValues {
    inset: taffy::Rect<Inset>,
    margin: taffy::Rect<Margin>,
    size: taffy::Size<Size>,
    min_size: taffy::Size<Size>,
    max_size: taffy::Size<MaxSize>,
}

impl AnchorUsedValues {
    /// Whether this positioned box has any anchor-dependent lengths.
    pub fn is_needed(style: &style::properties::ComputedValues) -> bool {
        let p = style.get_position();
        let m = style.get_margin();
        [&p.left, &p.right, &p.top, &p.bottom].iter().any(|v| {
            matches!(
                v,
                Inset::AnchorFunction(_)
                    | Inset::AnchorSizeFunction(_)
                    | Inset::AnchorContainingCalcFunction(_)
            )
        }) || [&p.width, &p.height, &p.min_width, &p.min_height]
            .iter()
            .any(|v| {
                matches!(
                    v,
                    Size::AnchorSizeFunction(_) | Size::AnchorContainingCalcFunction(_)
                )
            })
            || [&p.max_width, &p.max_height].iter().any(|v| {
                matches!(
                    v,
                    MaxSize::AnchorSizeFunction(_) | MaxSize::AnchorContainingCalcFunction(_)
                )
            })
            || [
                &m.margin_left,
                &m.margin_right,
                &m.margin_top,
                &m.margin_bottom,
            ]
            .iter()
            .any(|v| {
                matches!(
                    v,
                    Margin::AnchorSizeFunction(_) | Margin::AnchorContainingCalcFunction(_)
                )
            })
    }

    /// Resolve the box against geometry available at placement time.
    pub fn resolve(
        style: &style::properties::ComputedValues,
        resolver: &impl AnchorResolver,
    ) -> Self {
        let position = style.get_position();
        let margins = style.get_margin();
        let inset = taffy::Rect {
            left: inset(&position.left, PhysicalSide::Left, resolver).unwrap_or(Inset::Auto),
            right: inset(&position.right, PhysicalSide::Right, resolver).unwrap_or(Inset::Auto),
            top: inset(&position.top, PhysicalSide::Top, resolver).unwrap_or(Inset::Auto),
            bottom: inset(&position.bottom, PhysicalSide::Bottom, resolver).unwrap_or(Inset::Auto),
        };
        let zero = || Margin::LengthPercentage(LengthPercentage::new_length(Length::new(0.0)));
        let margin = taffy::Rect {
            left: margin(&margins.margin_left, PhysicalAxis::Horizontal, resolver)
                .unwrap_or_else(zero),
            right: margin(&margins.margin_right, PhysicalAxis::Horizontal, resolver)
                .unwrap_or_else(zero),
            top: margin(&margins.margin_top, PhysicalAxis::Vertical, resolver).unwrap_or_else(zero),
            bottom: margin(&margins.margin_bottom, PhysicalAxis::Vertical, resolver)
                .unwrap_or_else(zero),
        };
        let size_value = taffy::Size {
            width: size(&position.width, PhysicalAxis::Horizontal, resolver).unwrap_or(Size::Auto),
            height: size(&position.height, PhysicalAxis::Vertical, resolver).unwrap_or(Size::Auto),
        };
        let min_size = taffy::Size {
            width: size(&position.min_width, PhysicalAxis::Horizontal, resolver)
                .unwrap_or(Size::Auto),
            height: size(&position.min_height, PhysicalAxis::Vertical, resolver)
                .unwrap_or(Size::Auto),
        };
        let max_size = taffy::Size {
            width: max_size(&position.max_width, PhysicalAxis::Horizontal, resolver)
                .unwrap_or(MaxSize::None),
            height: max_size(&position.max_height, PhysicalAxis::Vertical, resolver)
                .unwrap_or(MaxSize::None),
        };
        Self {
            inset,
            margin,
            size: size_value,
            min_size,
            max_size,
        }
    }

    pub(crate) fn inset(&self) -> taffy::Rect<taffy::LengthPercentageAuto> {
        taffy::Rect {
            left: convert::inset(&self.inset.left),
            right: convert::inset(&self.inset.right),
            top: convert::inset(&self.inset.top),
            bottom: convert::inset(&self.inset.bottom),
        }
    }

    pub(crate) fn margin(&self) -> taffy::Rect<taffy::LengthPercentageAuto> {
        taffy::Rect {
            left: convert::margin(&self.margin.left),
            right: convert::margin(&self.margin.right),
            top: convert::margin(&self.margin.top),
            bottom: convert::margin(&self.margin.bottom),
        }
    }

    pub(crate) fn size(&self) -> taffy::Size<taffy::Dimension> {
        taffy::Size {
            width: convert::dimension(&self.size.width),
            height: convert::dimension(&self.size.height),
        }
    }

    pub(crate) fn min_size(&self) -> taffy::Size<taffy::LengthPercentageAuto> {
        taffy::Size {
            width: convert::min_size(&self.min_size.width),
            height: convert::min_size(&self.min_size.height),
        }
    }

    pub(crate) fn max_size(&self) -> taffy::Size<taffy::LengthPercentageAuto> {
        taffy::Size {
            width: convert::max_size(&self.max_size.width),
            height: convert::max_size(&self.max_size.height),
        }
    }
}
