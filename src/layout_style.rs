use rquickjs::{Object, Value};
use taffy::{prelude::*, style::Overflow};

use crate::native::Kind;

pub fn defaults(kind: Kind) -> Style {
    let (inset, gap): (f32, f32) = if kind == Kind::Panel {
        (16.0, 10.0)
    } else {
        (0.0, 8.0)
    };
    Style {
        flex_direction: FlexDirection::Column,
        flex_shrink: 0.0,
        min_size: Size {
            width: length(0.0_f32),
            height: length(0.0_f32),
        },
        align_content: Some(AlignContent::FlexStart),
        gap: Size {
            width: length(gap),
            height: length(gap),
        },
        padding: Rect::length(inset),
        overflow: taffy::geometry::Point {
            x: Overflow::Visible,
            y: if kind == Kind::Scroll {
                Overflow::Scroll
            } else {
                Overflow::Visible
            },
        },
        ..Style::default()
    }
}

pub fn from_js(kind: Kind, props: &Object<'_>) -> rquickjs::Result<Style> {
    let mut style = defaults(kind);
    match props.get::<_, Option<String>>("display")?.as_deref() {
        Some("flex") => style.flex_direction = FlexDirection::Row,
        Some("grid") => {
            style.display = Display::Grid;
            style.align_content = None;
        }
        Some("none") => style.display = Display::None,
        _ => {}
    }
    style.flex_direction = match props.get::<_, Option<String>>("flexDirection")?.as_deref() {
        Some("column") => FlexDirection::Column,
        Some("column-reverse") => FlexDirection::ColumnReverse,
        Some("row") => FlexDirection::Row,
        Some("row-reverse") => FlexDirection::RowReverse,
        _ => style.flex_direction,
    };
    style.flex_wrap = match props.get::<_, Option<String>>("flexWrap")?.as_deref() {
        Some("wrap") => FlexWrap::Wrap,
        Some("wrap-reverse") => FlexWrap::WrapReverse,
        _ => FlexWrap::NoWrap,
    };
    if let Some(flex) = number(props, "flex")? {
        style.flex_grow = flex;
        style.flex_shrink = 1.0;
        style.flex_basis = length(0.0_f32);
    }
    style.flex_grow = number(props, "flexGrow")?.unwrap_or(style.flex_grow);
    style.flex_shrink = number(props, "flexShrink")?.unwrap_or(style.flex_shrink);
    style.flex_basis = dimension(props, "flexBasis", style.flex_basis)?;
    style.size.width = dimension(props, "width", auto())?;
    style.size.height = dimension(props, "height", auto())?;
    style.min_size.width = dimension(props, "minWidth", style.min_size.width)?;
    style.min_size.height = dimension(props, "minHeight", style.min_size.height)?;
    style.max_size.width = dimension(props, "maxWidth", auto())?;
    style.max_size.height = dimension(props, "maxHeight", auto())?;
    style.aspect_ratio = number(props, "aspectRatio")?.filter(|n| *n > 0.0);
    let gap = length_percent(props, "gap", style.gap.width)?;
    style.gap.width = length_percent(props, "columnGap", gap)?;
    style.gap.height = length_percent(props, "rowGap", gap)?;
    let padding = length_percent(props, "padding", style.padding.left)?;
    style.padding = Rect {
        left: length_percent(props, "paddingLeft", padding)?,
        right: length_percent(props, "paddingRight", padding)?,
        top: length_percent(props, "paddingTop", padding)?,
        bottom: length_percent(props, "paddingBottom", padding)?,
    };
    let margin = offset(props, "margin", length(0.0_f32))?;
    style.margin = Rect {
        left: offset(props, "marginLeft", margin)?,
        right: offset(props, "marginRight", margin)?,
        top: offset(props, "marginTop", margin)?,
        bottom: offset(props, "marginBottom", margin)?,
    };
    style.align_items = items(props.get::<_, Option<String>>("alignItems")?.as_deref());
    style.align_self = items(props.get::<_, Option<String>>("alignSelf")?.as_deref());
    style.justify_content =
        distribution(props.get::<_, Option<String>>("justifyContent")?.as_deref());
    if let Some(value) = props.get::<_, Option<String>>("alignContent")? {
        style.align_content = distribution(Some(&value));
    }
    if props.get::<_, Option<String>>("position")?.as_deref() == Some("absolute") {
        style.position = Position::Absolute;
    }
    style.inset = Rect {
        left: offset(props, "left", auto())?,
        right: offset(props, "right", auto())?,
        top: offset(props, "top", auto())?,
        bottom: offset(props, "bottom", auto())?,
    };
    style.grid_template_columns = tracks(props, "gridTemplateColumns")?;
    style.grid_template_rows = tracks(props, "gridTemplateRows")?;
    style.grid_column = placement(props, "gridColumn")?;
    style.grid_row = placement(props, "gridRow")?;
    Ok(style)
}

fn number(props: &Object<'_>, key: &str) -> rquickjs::Result<Option<f32>> {
    Ok(props
        .get::<_, Value>(key)?
        .as_number()
        .map(|n| n as f32)
        .filter(|n| n.is_finite() && *n >= 0.0))
}

enum Length {
    Points(f32),
    Fraction(f32),
    Auto,
}

fn length_value(value: Value<'_>) -> rquickjs::Result<Option<Length>> {
    if let Some(n) = value.as_number() {
        return Ok(finite(n as f32).map(Length::Points));
    }
    let Some(text) = value.as_string() else {
        return Ok(None);
    };
    let text = text.to_string()?;
    let text = text.trim();
    Ok(if text == "auto" {
        Some(Length::Auto)
    } else if let Some(n) = text.strip_suffix('%').and_then(parse_number) {
        Some(Length::Fraction(n / 100.0))
    } else {
        text.strip_suffix("px")
            .and_then(parse_number)
            .map(Length::Points)
    })
}

fn finite(n: f32) -> Option<f32> {
    n.is_finite().then_some(n)
}
fn parse_number(text: &str) -> Option<f32> {
    text.parse().ok().and_then(finite)
}

fn dimension(props: &Object<'_>, key: &str, default: Dimension) -> rquickjs::Result<Dimension> {
    Ok(match length_value(props.get(key)?)? {
        Some(Length::Points(n)) => length(n.max(0.0)),
        Some(Length::Fraction(n)) => percent(n.max(0.0)),
        Some(Length::Auto) => auto(),
        None => default,
    })
}

fn length_percent(
    props: &Object<'_>,
    key: &str,
    default: LengthPercentage,
) -> rquickjs::Result<LengthPercentage> {
    Ok(match length_value(props.get(key)?)? {
        Some(Length::Points(n)) => length(n.max(0.0)),
        Some(Length::Fraction(n)) => percent(n.max(0.0)),
        _ => default,
    })
}

fn offset(
    props: &Object<'_>,
    key: &str,
    default: LengthPercentageAuto,
) -> rquickjs::Result<LengthPercentageAuto> {
    Ok(match length_value(props.get(key)?)? {
        Some(Length::Points(n)) => length(n),
        Some(Length::Fraction(n)) => percent(n),
        Some(Length::Auto) => auto(),
        None => default,
    })
}

fn items(value: Option<&str>) -> Option<AlignItems> {
    Some(match value? {
        "start" => AlignItems::Start,
        "end" => AlignItems::End,
        "flex-start" => AlignItems::FlexStart,
        "flex-end" => AlignItems::FlexEnd,
        "center" => AlignItems::Center,
        "stretch" => AlignItems::Stretch,
        "baseline" => AlignItems::Baseline,
        _ => return None,
    })
}

fn distribution(value: Option<&str>) -> Option<AlignContent> {
    Some(match value? {
        "start" => AlignContent::Start,
        "end" => AlignContent::End,
        "flex-start" => AlignContent::FlexStart,
        "flex-end" => AlignContent::FlexEnd,
        "center" => AlignContent::Center,
        "stretch" => AlignContent::Stretch,
        "space-between" => AlignContent::SpaceBetween,
        "space-around" => AlignContent::SpaceAround,
        "space-evenly" => AlignContent::SpaceEvenly,
        _ => return None,
    })
}

fn tracks(props: &Object<'_>, key: &str) -> rquickjs::Result<Vec<GridTemplateComponent<String>>> {
    let value: Value = props.get(key)?;
    if let Some(count) = value.as_int() {
        return Ok(evenly_sized_tracks(count.clamp(0, 128) as u16));
    }
    let Some(value) = value.as_string() else {
        return Ok(Vec::new());
    };
    let value = value.to_string()?;
    let value = value.trim();
    if let Some((count, pattern)) = value
        .strip_prefix("repeat(")
        .and_then(|v| v.strip_suffix(')'))
        .and_then(|v| v.split_once(','))
        && let Ok(count) = count.trim().parse::<u16>()
        && (1..=128).contains(&count)
        && let Some(pattern) = pattern
            .split_whitespace()
            .map(track)
            .collect::<Option<Vec<TrackSizingFunction>>>()
        && !pattern.is_empty()
        && pattern.len() * usize::from(count) <= 128
    {
        return Ok(vec![repeat(count, pattern)]);
    }
    Ok(value
        .split_whitespace()
        .take(128)
        .map(|part| track(part).map(GridTemplateComponent::Single))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default())
}

fn track(text: &str) -> Option<TrackSizingFunction> {
    match text {
        "auto" => Some(auto()),
        "min-content" => Some(min_content()),
        "max-content" => Some(max_content()),
        _ => {
            if let Some(n) = text.strip_suffix("fr").and_then(parse_number) {
                Some(flex(n.max(0.0)))
            } else if let Some(n) = text.strip_suffix('%').and_then(parse_number) {
                Some(percent(n.max(0.0) / 100.0))
            } else {
                text.strip_suffix("px")
                    .and_then(parse_number)
                    .map(|n| length(n.max(0.0)))
            }
        }
    }
}

fn placement(props: &Object<'_>, key: &str) -> rquickjs::Result<Line<GridPlacement>> {
    let value: Value = props.get(key)?;
    if let Some(n) = value.as_int() {
        return Ok(Line {
            start: line(n.clamp(-128, 128) as i16),
            end: auto(),
        });
    }
    let Some(value) = value.as_string() else {
        return Ok(Line {
            start: auto(),
            end: auto(),
        });
    };
    let value = value.to_string()?;
    let (start, end) = value.split_once('/').unwrap_or((&value, "auto"));
    let item = |s: &str| {
        let s = s.trim();
        if let Some(n) = s
            .strip_prefix("span ")
            .and_then(|n| n.trim().parse::<u16>().ok())
        {
            span(n.clamp(1, 128))
        } else if let Ok(n) = s.parse::<i16>() {
            line(n.clamp(-128, 128))
        } else {
            auto()
        }
    };
    Ok(Line {
        start: item(start),
        end: item(end),
    })
}
