//! Text lines of a control panel, with the mouse targets that they contain.

use std::ops::Range;

use unicode_width::UnicodeWidthChar;

use crate::settings::Key;

/// The end of a target that covers the row up to the panel edge.
const ROW_END: usize = usize::MAX;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub selected: bool,
    /// The columns that send a key when clicked. The first match wins.
    targets: Vec<(Range<usize>, Key)>,
}

impl Line {
    pub(crate) fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Appends `text`, which sends `key` when clicked.
    pub(crate) fn target(mut self, text: &str, key: Key) -> Self {
        let start = columns_of(&self.text);
        self.text.push_str(text);
        self.targets.push((start..columns_of(&self.text), key));
        self
    }

    pub(crate) fn then(mut self, text: &str) -> Self {
        self.text.push_str(text);
        self
    }

    /// Makes the rest of the row send `key`.
    pub(crate) fn row(mut self, key: Key, selected: bool) -> Self {
        self.targets.push((0..ROW_END, key));
        self.selected(selected)
    }

    pub(crate) fn key_at(&self, column: usize) -> Option<Key> {
        self.targets
            .iter()
            .find(|(range, _)| range.contains(&column))
            .map(|(_, key)| *key)
    }

    /// Breaks the line at spaces. Each piece keeps the targets inside it.
    pub(crate) fn wrap(&self, columns: usize) -> Vec<Self> {
        let mut wrapped = Vec::new();
        let mut rest = self.text.as_str();
        while columns_of(rest) > columns {
            let prefix = truncate(rest, columns);
            let ends_a_word = rest[prefix.len()..].starts_with(' ');
            let end = prefix
                .trim_end()
                .rfind(' ')
                .filter(|&index| index > 1 && !ends_a_word)
                .unwrap_or(prefix.len());
            if end == 0 {
                break;
            }
            wrapped.push(self.piece(rest, &rest[..end]));
            rest = rest[end..].trim_start();
        }
        wrapped.push(self.piece(rest, rest));
        wrapped
    }

    /// The start of the line without its indent.
    pub(crate) fn compact(&self, columns: usize) -> Self {
        let rest = self.text.trim_start();
        self.piece(rest, &truncate(rest, columns))
    }

    /// The most useful part of the line that fits in `columns`.
    pub(crate) fn fit(&self, columns: usize) -> Self {
        self.fit_controls(columns)
            .unwrap_or_else(|| self.compact(columns))
    }

    /// Shortens a line with two controls: first the label before them, then the value between
    /// them. `None` when the controls alone do not fit.
    fn fit_controls(&self, columns: usize) -> Option<Self> {
        let mut controls = self
            .targets
            .iter()
            .filter(|(range, _)| range.end != ROW_END);
        let ((left, left_key), (right, right_key)) = (controls.next()?, controls.next()?);
        let text = |range: Range<usize>| {
            let start = truncate(&self.text, range.start).len();
            &self.text[start..truncate(&self.text, range.end).len()]
        };
        let spare = columns.checked_sub(left.len() + right.len())?;
        let value = truncate(text(left.end..right.start), spare);
        let label = truncate(text(0..left.start).trim(), spare - columns_of(&value));
        let mut line = Self::new(label)
            .target(text(left.clone()), *left_key)
            .then(&value)
            .target(text(right.clone()), *right_key)
            .selected(self.selected);
        line.targets.extend(
            self.targets
                .iter()
                .filter(|(range, _)| range.end == ROW_END)
                .cloned(),
        );
        Some(line)
    }

    /// `text` starts where `rest`, the end of this line, starts.
    fn piece(&self, rest: &str, text: &str) -> Self {
        let start = columns_of(&self.text[..self.text.len() - rest.len()]);
        let width = columns_of(text);
        let targets = self
            .targets
            .iter()
            .filter_map(|(range, key)| {
                let from = range.start.saturating_sub(start);
                let to = match range.end {
                    ROW_END => ROW_END,
                    end => end.saturating_sub(start).min(width),
                };
                (from < to).then_some((from..to, *key))
            })
            .collect();
        Self {
            text: text.into(),
            selected: self.selected,
            targets,
        }
    }
}

pub(crate) fn columns_of(text: &str) -> usize {
    text.chars().filter_map(UnicodeWidthChar::width).sum()
}

pub(crate) fn truncate(label: &str, columns: usize) -> String {
    let mut used = 0;
    label
        .chars()
        .take_while(|character| {
            used += character.width().unwrap_or(0);
            used <= columns
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_pieces_keep_their_own_targets() {
        let line = Line::new(" Bloom")
            .target(" < ", Key::Left)
            .then("50%")
            .target(" > ", Key::Right)
            .row(Key::Row(3), true);
        assert_eq!(line.key_at(1), Some(Key::Row(3)));
        assert_eq!(line.key_at(7), Some(Key::Left));
        assert_eq!(line.key_at(13), Some(Key::Right));
        assert_eq!(line.key_at(70), Some(Key::Row(3)));

        let wrapped = line.wrap(9);
        let texts: Vec<_> = wrapped.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, [" Bloom", "< 50% > "]);
        assert_eq!(wrapped[0].key_at(3), Some(Key::Row(3)));
        assert_eq!(wrapped[1].key_at(0), Some(Key::Left));
        assert_eq!(wrapped[1].key_at(3), Some(Key::Row(3)));
        assert_eq!(wrapped[1].key_at(6), Some(Key::Right));
        assert!(wrapped.iter().all(|line| line.selected));

        let short = line.fit_controls(12).unwrap();
        assert_eq!(short.text, "Blo < 50% > ");
        assert_eq!(short.key_at(0), Some(Key::Row(3)));
        assert_eq!(short.key_at(3), Some(Key::Left));
        assert_eq!(short.key_at(11), Some(Key::Right));
        assert_eq!(line.fit_controls(8).unwrap().text, " < 50 > ");
        assert_eq!(line.fit_controls(6).unwrap().text, " <  > ");
        assert_eq!(line.fit_controls(5), None);

        let compact = line.compact(7);
        assert_eq!(compact.text, "Bloom <");
        assert_eq!(compact.key_at(6), Some(Key::Left));
    }
}
