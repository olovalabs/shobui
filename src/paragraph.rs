use std::sync::Arc;

use unicode_linebreak::linebreaks;
use unicode_segmentation::UnicodeSegmentation;

use crate::text::{Font, TextLayout};

const HARD_BREAKS: [char; 7] = [
    '\r', '\n', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
];

pub struct Paragraph {
    pub lines: Vec<Arc<TextLayout>>,
    pub line_height: f32,
}

impl Paragraph {
    pub fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_height
    }
}

/// Shapes each visual line separately. Trailing spaces and tabs do not occupy line width.
pub fn layout(
    font: &Font,
    text: &str,
    size: f32,
    width: f32,
    line_height: f32,
    max_lines: Option<usize>,
) -> Paragraph {
    let mut paragraph = Paragraph {
        lines: Vec::new(),
        line_height,
    };
    let limit = max_lines.unwrap_or(usize::MAX);
    let width = width.max(0.0);
    let mut bounds = Vec::new();
    let mut hard_lines = hard_lines(text);
    while paragraph.lines.len() < limit {
        let Some(hard_line) = hard_lines.next() else {
            break;
        };
        if hard_line.is_empty() || width == f32::INFINITY {
            let end = if hard_line.ends_with([' ', '\t']) {
                hard_line
                    .grapheme_indices(true)
                    .rfind(|(_, grapheme)| !matches!(*grapheme, " " | "\t"))
                    .map_or(0, |(start, grapheme)| start + grapheme.len())
            } else {
                hard_line.len()
            };
            paragraph
                .lines
                .push(Arc::new(font.layout(&hard_line[..end], size)));
            continue;
        }
        if hard_line.len() <= 128 {
            let line = font.layout(hard_line.trim_end_matches([' ', '\t']), size);
            if line.advance <= width {
                paragraph.lines.push(Arc::new(line));
                continue;
            }
        }
        let mut breaks = linebreaks(hard_line).peekable();
        let mut start = 0;
        while start < hard_line.len() && paragraph.lines.len() < limit {
            let text = &hard_line[start..];
            let (fitted, mut shaped) = fitting_prefix(font, text, size, width, &mut bounds);
            let mut chosen = fitted;
            let fit = bounds[fitted];
            if fit.end < text.len() {
                // A UAX #14 opportunity need not also be a grapheme boundary.
                let mut edges = bounds[..=fitted].iter().enumerate().peekable();
                while let Some((end, _)) = breaks.next_if(|&(end, _)| end <= start + fit.end) {
                    while let Some((i, edge)) = edges.next_if(|(_, edge)| start + edge.end <= end) {
                        if start + edge.end == end {
                            chosen = i;
                            break;
                        }
                    }
                }
                let choice = bounds[chosen];
                if choice.content_end != fit.content_end {
                    let trial = font.layout(&text[..choice.content_end], size);
                    if trial.advance <= width {
                        shaped = trial;
                    } else {
                        // A shorter substring can be wider under contextual shaping.
                        chosen = fitted;
                    }
                }
            }
            paragraph.lines.push(Arc::new(shaped));
            start += bounds[chosen].end;
        }
    }
    paragraph
}

fn hard_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest.take()?;
        if let Some((line, tail)) = text.split_once(HARD_BREAKS) {
            rest = Some(if text.as_bytes()[line.len()] == b'\r' {
                tail.strip_prefix('\n').unwrap_or(tail)
            } else {
                tail
            });
            Some(line)
        } else {
            Some(text)
        }
    })
}

#[derive(Clone, Copy)]
struct Boundary {
    end: usize,
    content_end: usize,
}

fn fitting_prefix(
    font: &Font,
    text: &str,
    size: f32,
    width: f32,
    bounds: &mut Vec<Boundary>,
) -> (usize, TextLayout) {
    let mut edges = text
        .grapheme_indices(true)
        .scan(0, |content_end, (start, grapheme)| {
            let end = start + grapheme.len();
            if !matches!(grapheme, " " | "\t") {
                *content_end = end;
            }
            Some(Boundary {
                end,
                content_end: *content_end,
            })
        });
    bounds.clear();
    let first = edges.next().expect("nonempty line");
    bounds.push(first);
    let mut shaped = font.layout(&text[..first.content_end], size);
    if shaped.advance > width || first.end == text.len() {
        // Always make progress, even when one grapheme is wider than the line.
        return (0, shaped);
    }

    // Grow a local probe geometrically. Never shape the unbounded remainder of
    // an overlong token just to learn where this line ends.
    let (mut fit, mut overflow) = (0, 1);
    loop {
        bounds.extend(edges.by_ref().take(overflow + 1 - bounds.len()));
        overflow = bounds.len() - 1;
        let edge = bounds[overflow];
        if edge.content_end != bounds[fit].content_end {
            let trial = font.layout(&text[..edge.content_end], size);
            if trial.advance > width {
                break;
            }
            shaped = trial;
        }
        fit = overflow;
        if edge.end == text.len() {
            return (fit, shaped);
        }
        overflow = 2 * fit + 1;
    }

    // Refine the first overflow bracket, keeping the last measured fitting layout.
    // Contextual shaping can change advances, so each candidate is shaped as a line.
    while overflow - fit > 1 {
        let mid = fit + (overflow - fit) / 2;
        let end = bounds[mid].content_end;
        if end == bounds[fit].content_end {
            fit = mid;
        } else if end == bounds[overflow].content_end {
            overflow = mid;
        } else {
            let trial = font.layout(&text[..end], size);
            if trial.advance > width {
                overflow = mid;
            } else {
                fit = mid;
                shaped = trial;
            }
        }
    }
    (fit, shaped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: f32 = 18.0;
    const LINE_HEIGHT: f32 = 24.0;

    fn assert_lines(font: &Font, paragraph: &Paragraph, expected: &[&str]) {
        assert_eq!(paragraph.lines.len(), expected.len());
        for (actual, text) in paragraph.lines.iter().zip(expected) {
            let expected = font.layout(text, SIZE);
            assert_eq!(actual.advance, expected.advance, "{text:?}");
            assert_eq!(actual.glyphs.len(), expected.glyphs.len(), "{text:?}");
            for (actual, expected) in actual.glyphs.iter().zip(&expected.glyphs) {
                assert_eq!(
                    (actual.id, actual.x, actual.y),
                    (expected.id, expected.x, expected.y),
                    "{text:?}"
                );
            }
        }
    }

    #[test]
    fn hard_breaks_keep_empty_lines_and_treat_crlf_as_one_break() {
        let font = Font::builtin();
        let paragraph = layout(
            &font,
            "\r\nfirst\n\nsecond\u{2028}third\r",
            SIZE,
            1_000.0,
            LINE_HEIGHT,
            None,
        );
        assert_lines(&font, &paragraph, &["", "first", "", "second", "third", ""]);
        assert_eq!(paragraph.height(), 6.0 * LINE_HEIGHT);
        assert_lines(
            &font,
            &layout(&font, "", SIZE, 0.0, LINE_HEIGHT, None),
            &[""],
        );
    }

    #[test]
    fn wraps_at_unicode_opportunities_before_splitting_words() {
        let font = Font::builtin();
        let width = font.layout("WW\u{200b}n", SIZE).advance;
        let paragraph = layout(&font, "WW\u{200b}nn", SIZE, width, LINE_HEIGHT, None);
        assert_lines(&font, &paragraph, &["WW\u{200b}", "nn"]);
        let width = font.layout("Wide", SIZE).advance;
        let paragraph = layout(&font, "Wide next", SIZE, width, LINE_HEIGHT, None);
        assert_lines(&font, &paragraph, &["Wide", "next"]);
    }

    #[test]
    fn narrow_lines_never_split_extended_graphemes() {
        let font = Font::builtin();
        let paragraph = layout(&font, "a👩‍💻e\u{301}🇺🇸z", SIZE, 0.0, LINE_HEIGHT, None);
        assert_lines(&font, &paragraph, &["a", "👩‍💻", "e\u{301}", "🇺🇸", "z"]);
    }

    #[test]
    fn overlong_token_wraps_into_width_bounded_lines() {
        let font = Font::builtin();
        let full_line = "x".repeat(31);
        let width = font.layout(&full_line, SIZE).advance;
        let paragraph = layout(&font, &"x".repeat(4_097), SIZE, width, LINE_HEIGHT, None);
        assert_eq!(paragraph.lines.len(), 133);
        for line in &paragraph.lines[..132] {
            assert_eq!(line.advance, width);
        }
        assert_eq!(
            paragraph.lines[132].advance,
            font.layout("xxxxx", SIZE).advance,
        );
    }

    #[test]
    fn line_cap_clips_hard_and_soft_lines() {
        let font = Font::builtin();
        let paragraph = layout(&font, "\nabc\nlast", SIZE, 0.0, LINE_HEIGHT, Some(2));
        assert_lines(&font, &paragraph, &["", "a"]);
        assert_eq!(paragraph.height(), 2.0 * LINE_HEIGHT);
        let none = layout(&font, "text", SIZE, 0.0, LINE_HEIGHT, Some(0));
        assert_lines(&font, &none, &[]);
        assert_eq!(none.height(), 0.0);
    }
}
