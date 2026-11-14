//! Line breaking and column widths. Shared by the raster renderer (widths in
//! dots) and the text mode (widths in characters, each 1.0 wide).

use std::ops::Range;

use crate::doc::{Cell, Width};

/// How a character takes part in line breaking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An ordinary character.
    Char,
    /// A space where a line may break; dropped at the end of a line.
    Space,
    /// A no-break space (U+00A0 and friends): blank, but never a break.
    Glue,
    /// A line may break after this character (a hyphen between letters).
    BreakAfter,
    /// A forced line break (`'\n'`).
    Newline,
}

/// Something with a width that line breaking can place.
pub(crate) trait Measured {
    fn width(&self) -> f32;
    fn kind(&self) -> Kind;
}

/// Tolerance for float rounding when comparing widths.
const EPS: f32 = 0.01;

/// Splits `items` into lines no wider than `max`, returning the item range of
/// each line without trailing spaces. Breaks prefer spaces (and hyphens between
/// letters); a word that is wider than a whole line is broken at its last
/// no-break space that fits, or else between characters, so nothing is ever
/// cut off. Every paragraph (text between forced breaks) yields at least one
/// line, so an empty string is one empty line.
pub(crate) fn wrap<T: Measured>(items: &[T], max: f32) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, item) in items.iter().enumerate() {
        if item.kind() == Kind::Newline {
            wrap_paragraph(items, start, i, max, &mut lines);
            start = i + 1;
        }
    }
    wrap_paragraph(items, start, items.len(), max, &mut lines);
    lines
}

fn wrap_paragraph<T: Measured>(items: &[T], mut start: usize, end: usize, max: f32, lines: &mut Vec<Range<usize>>) {
    if start >= end {
        lines.push(start..start);
        return;
    }
    loop {
        let mut x = 0.0;
        let mut last_break = None;
        let mut k = start;
        while k < end {
            let item = &items[k];
            match item.kind() {
                Kind::Space => {
                    // A line may end before this space; spaces themselves may hang.
                    last_break = Some(k);
                    x += item.width();
                    k += 1;
                    continue;
                }
                _ => {
                    if k > start && x + item.width() > max + EPS {
                        break;
                    }
                    x += item.width();
                    if item.kind() == Kind::BreakAfter {
                        last_break = Some(k + 1);
                    }
                    k += 1;
                }
            }
        }
        if k >= end {
            lines.push(start..trim_end(items, start, end));
            return;
        }
        // Item `k` does not fit: end the line at the last break opportunity,
        // or break the over-long word as gently as possible.
        let (line_end, next) = match last_break {
            Some(b) if b > start => (b, b),
            _ => match (start + 1..k).rev().find(|&g| items[g].kind() == Kind::Glue) {
                Some(g) => (g, g + 1),
                None => (k, k),
            },
        };
        lines.push(start..trim_end(items, start, line_end));
        start = next;
        while start < end && items[start].kind() == Kind::Space {
            start += 1;
        }
        if start >= end {
            return;
        }
    }
}

fn trim_end<T: Measured>(items: &[T], start: usize, mut end: usize) -> usize {
    while end > start && items[end - 1].kind() == Kind::Space {
        end -= 1;
    }
    end
}

/// The total width of a run of items.
pub(crate) fn run_width<T: Measured>(items: &[T]) -> f32 {
    items.iter().map(Measured::width).sum()
}

/// The width of the widest forced line (text between `'\n'`s).
pub(crate) fn natural_width<T: Measured>(items: &[T]) -> f32 {
    items.split(|item| item.kind() == Kind::Newline).map(|line| run_width(&line[..trim_end(line, 0, line.len())])).fold(0.0, f32::max)
}

/// Works out how wide each cell of a row is.
///
/// `total` is the row width and `gap` the space between neighbouring cells.
/// Percent cells take their share of the row (scaled down if they add up to
/// more than 100%), fit cells take their natural single-line width and fill
/// cells share what is left. When fit cells would squeeze the fill cells below
/// a third of the row (or below their own natural width, if smaller), the fit
/// cells are narrowed instead and will wrap, so no text is ever lost.
pub(crate) fn column_widths(cells: &[Cell], total: f32, gap: f32, natural: &[f32]) -> Vec<f32> {
    let n = cells.len();
    if n == 0 {
        return Vec::new();
    }
    let content = (total - gap * (n - 1) as f32).max(0.0);
    let mut widths = vec![0.0f32; n];

    let pct_sum: f32 = cells
        .iter()
        .map(|c| match c.width {
            Width::Percent(p) => p.min(100) as f32,
            _ => 0.0,
        })
        .sum();
    let pct_scale = if pct_sum > 100.0 { 100.0 / pct_sum } else { 1.0 };
    let mut fixed = 0.0;
    for (i, cell) in cells.iter().enumerate() {
        if let Width::Percent(p) = cell.width {
            widths[i] = content * p.min(100) as f32 / 100.0 * pct_scale;
            fixed += widths[i];
        }
    }

    let fill_count = cells.iter().filter(|c| c.width == Width::Fill).count();
    let fill_need: f32 = if fill_count == 0 {
        0.0
    } else {
        let natural_fill: f32 = cells.iter().zip(natural).filter(|(c, _)| c.width == Width::Fill).map(|(_, w)| *w).sum();
        natural_fill.min(content / 3.0)
    };
    let fit_total: f32 = cells.iter().zip(natural).filter(|(c, _)| c.width == Width::Fit).map(|(_, w)| *w).sum();
    let fit_room = (content - fixed - fill_need).max(0.0);
    let fit_scale = if fit_total > fit_room && fit_total > 0.0 { fit_room / fit_total } else { 1.0 };
    let mut used = fixed;
    for (i, cell) in cells.iter().enumerate() {
        if cell.width == Width::Fit {
            widths[i] = natural[i] * fit_scale;
            used += widths[i];
        }
    }

    if fill_count > 0 {
        let each = (content - used).max(0.0) / fill_count as f32;
        for (i, cell) in cells.iter().enumerate() {
            if cell.width == Width::Fill {
                widths[i] = each;
            }
        }
    }
    widths
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A test item: one character per item, width 1.0 (or 0 for newlines).
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Ch(pub char);

    impl Measured for Ch {
        fn width(&self) -> f32 {
            if self.0 == '\n' { 0.0 } else { 1.0 }
        }
        fn kind(&self) -> Kind {
            match self.0 {
                ' ' => Kind::Space,
                '\u{a0}' => Kind::Glue,
                '\n' => Kind::Newline,
                _ => Kind::Char,
            }
        }
    }

    fn lines(text: &str, max: f32) -> Vec<String> {
        let items: Vec<Ch> = text.chars().map(Ch).collect();
        wrap(&items, max).into_iter().map(|r| items[r].iter().map(|c| c.0).collect()).collect()
    }

    #[test]
    fn wraps_on_spaces_and_drops_them() {
        assert_eq!(lines("one two three", 7.0), vec!["one two", "three"]);
        assert_eq!(lines("one two three", 3.0), vec!["one", "two", "thr", "ee"]);
        assert_eq!(lines("a  b", 1.0), vec!["a", "b"]);
    }

    #[test]
    fn forced_breaks_and_empty_lines() {
        assert_eq!(lines("a\n\nb", 10.0), vec!["a", "", "b"]);
        assert_eq!(lines("", 10.0), vec![""]);
        assert_eq!(lines("a\n", 10.0), vec!["a", ""]);
    }

    #[test]
    fn never_breaks_at_nbsp_unless_the_word_cannot_fit() {
        // "125 000" is 7 wide; with 8 columns it moves to the next line whole.
        assert_eq!(lines("Sum 125\u{a0}000", 8.0), vec!["Sum", "125\u{a0}000"]);
        // Wider than a whole line: break at the no-break space, not mid-number.
        assert_eq!(lines("1\u{a0}250\u{a0}000", 6.0), vec!["1\u{a0}250", "000"]);
    }

    fn cell(width: Width) -> Cell {
        Cell { text: String::new(), width, align: Default::default(), weight: None }
    }

    #[test]
    fn column_widths_fill_fit_percent() {
        let cells = [cell(Width::Fill), cell(Width::Fit)];
        assert_eq!(column_widths(&cells, 100.0, 4.0, &[300.0, 20.0]), vec![76.0, 20.0]);
        let cells = [cell(Width::Percent(50)), cell(Width::Percent(50))];
        assert_eq!(column_widths(&cells, 102.0, 2.0, &[0.0, 0.0]), vec![50.0, 50.0]);
        // Over 100% is scaled down.
        let cells = [cell(Width::Percent(80)), cell(Width::Percent(80))];
        assert_eq!(column_widths(&cells, 100.0, 0.0, &[0.0, 0.0]), vec![50.0, 50.0]);
        // A huge fit cell leaves a third of the row to the fill cell.
        let cells = [cell(Width::Fill), cell(Width::Fit)];
        let w = column_widths(&cells, 90.0, 0.0, &[200.0, 500.0]);
        assert!((w[0] - 30.0).abs() < 0.01 && (w[1] - 60.0).abs() < 0.01, "{w:?}");
    }
}
