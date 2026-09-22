//! The composer's rich text, as T3 Code's rich text composer holds it: the
//! box shows styled text with no markers in it, the message keeps markdown
//! (`**bold**`), and this module goes between the two. Bold, italic,
//! strikethrough and inline code only; unmatched markers stay literal text,
//! so nothing typed is lost. A port of T3 Code's `composer-rich-text.ts`
//! (the parser) and the serializer of `composer-rich-text-doc.ts`, plus
//! Tiptap's mark input rules (what typing the closing marker does).

use std::ops::Range;

/// One of the styles a stretch of text can carry.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Mark {
    /// Outermost first when nested, so closers mirror openers (T3 Code's
    /// `MARK_NESTING_ORDER`).
    pub const NESTING_ORDER: [Mark; 4] = [Mark::Strike, Mark::Bold, Mark::Italic, Mark::Code];

    pub fn delimiter(self) -> &'static str {
        match self {
            Mark::Bold => "**",
            Mark::Italic => "*",
            Mark::Strike => "~~",
            Mark::Code => "`",
        }
    }

    fn bit(self) -> u8 {
        match self {
            Mark::Bold => 1,
            Mark::Italic => 2,
            Mark::Strike => 4,
            Mark::Code => 8,
        }
    }
}

/// The marks on a piece of text.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Hash)]
pub struct Marks(u8);

impl Marks {
    pub const NONE: Marks = Marks(0);

    pub fn of(mark: Mark) -> Marks {
        Marks(mark.bit())
    }

    pub fn has(self, mark: Mark) -> bool {
        self.0 & mark.bit() != 0
    }

    pub fn with(self, mark: Mark) -> Marks {
        Marks(self.0 | mark.bit())
    }

    pub fn without(self, mark: Mark) -> Marks {
        Marks(self.0 & !mark.bit())
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The marks, in nesting order.
    pub fn iter(self) -> impl Iterator<Item = Mark> {
        Mark::NESTING_ORDER.into_iter().filter(move |m| self.has(*m))
    }
}

/// A stretch of parsed text and the marks on it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Span {
    pub text: String,
    pub marks: Marks,
}

fn push_span(spans: &mut Vec<Span>, text: &str, marks: Marks) {
    if text.is_empty() {
        return;
    }
    match spans.last_mut() {
        Some(last) if last.marks == marks => last.text.push_str(text),
        _ => spans.push(Span { text: text.to_string(), marks }),
    }
}

struct Frame {
    delimiter: String,
    mark: Mark,
    spans: Vec<Span>,
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Parse the supported inline styles of one line, leaving unmatched and
/// escaped markers literal (T3 Code's `parseInlineMarkdown`).
pub fn parse_inline(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let slice = |range: Range<usize>| chars[range].iter().collect::<String>();
    let mut root: Vec<Span> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    // The list a span goes to: the open frame's, or the root.
    fn current<'a>(root: &'a mut Vec<Span>, stack: &'a mut [Frame]) -> &'a mut Vec<Span> {
        match stack.last_mut() {
            Some(top) => &mut top.spans,
            None => root,
        }
    }
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\\' {
            let end = (index + 2).min(chars.len());
            push_span(current(&mut root, &mut stack), &slice(index..end), Marks::NONE);
            index = end;
            continue;
        }
        if ch == '`' {
            // Multi-backtick code stays literal; a single-backtick span owns
            // its contents.
            let run = chars[index..].iter().take_while(|c| **c == '`').count();
            let close = (index + run..chars.len())
                .find(|&i| chars[i..].len() >= run && chars[i..i + run].iter().all(|c| *c == '`'));
            match close {
                Some(close)
                    if run == 1
                        && close > index + 1
                        && !chars[index..close].contains(&'\n')
                        && chars.get(close + 1) != Some(&'`') =>
                {
                    push_span(current(&mut root, &mut stack), &slice(index + 1..close), Marks::of(Mark::Code));
                    index = close + 1;
                }
                _ => {
                    push_span(current(&mut root, &mut stack), &slice(index..index + run), Marks::NONE);
                    index += run;
                }
            }
            continue;
        }
        if ch != '*' && ch != '_' && ch != '~' {
            push_span(current(&mut root, &mut stack), &ch.to_string(), Marks::NONE);
            index += 1;
            continue;
        }
        let mut end = index;
        while chars.get(end) == Some(&ch) {
            end += 1;
        }
        let before = index.checked_sub(1).map(|i| chars[i]);
        let after = chars.get(end).copied();
        let can_close = before.is_some_and(|b| !b.is_whitespace()) && (ch != '_' || !after.is_some_and(is_word));
        let can_open = after.is_some_and(|a| !a.is_whitespace()) && (ch != '_' || !before.is_some_and(is_word));
        while index < end {
            let top_mark = stack.last().map(|f| f.mark);
            // Inside italic, a double marker opens bold before closing the
            // single marker. Once bold is active, closing runs unwind both.
            let opens_nested_bold = top_mark == Some(Mark::Italic)
                && end - index == 2
                && can_open
                && (ch == '*' || ch == '_')
                && !stack.iter().any(|f| f.mark == Mark::Bold);
            let closes = !opens_nested_bold
                && can_close
                && stack.last().is_some_and(|top| {
                    let d: Vec<char> = top.delimiter.chars().collect();
                    index + d.len() <= end && chars[index..index + d.len()] == d[..]
                });
            if closes {
                let top = stack.pop().expect("checked");
                let target = current(&mut root, &mut stack);
                for span in top.spans {
                    push_span(target, &span.text, span.marks.with(top.mark));
                }
                index += top.delimiter.chars().count();
            } else if can_open && (ch != '~' || end - index >= 2) {
                let length = if ch == '~' || end - index >= 2 { 2 } else { 1 };
                let mark = if ch == '~' {
                    Mark::Strike
                } else if length == 2 {
                    Mark::Bold
                } else {
                    Mark::Italic
                };
                // A mark cannot nest inside itself, including alternate
                // delimiters. This bounds the stack for arbitrary input.
                if stack.iter().any(|f| f.mark == mark) {
                    push_span(current(&mut root, &mut stack), &slice(index..end), Marks::NONE);
                    index = end;
                    continue;
                }
                stack.push(Frame { delimiter: ch.to_string().repeat(length), mark, spans: Vec::new() });
                index += length;
            } else {
                push_span(current(&mut root, &mut stack), &slice(index..end), Marks::NONE);
                index = end;
            }
        }
    }
    while let Some(frame) = stack.pop() {
        let target = match stack.last_mut() {
            Some(top) => &mut top.spans,
            None => &mut root,
        };
        push_span(target, &frame.delimiter, Marks::NONE);
        for span in frame.spans {
            push_span(target, &span.text, span.marks);
        }
    }
    root
}

/// The composer's text with the marks on each byte (a multi-byte character's
/// bytes share its marks; a newline carries none).
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct RichText {
    pub text: String,
    marks: Vec<Marks>,
}

/// One run of the markdown a [`RichText`] serializes to: the flat bytes it
/// covers and the markers written before and after them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MdRun {
    pub start: usize,
    pub len: usize,
    pub open: String,
    pub close: String,
}

/// A marker to show while the caret is on its styled range.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Marker {
    /// Flat offset the marker is drawn before.
    pub at: usize,
    pub text: String,
    pub closing: bool,
}

/// A styled stretch of the flat text with the markers around and within it
/// (T3 Code's `collectStyledRanges`): shown while the caret is on it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StyledRange {
    pub from: usize,
    pub to: usize,
    pub markers: Vec<Marker>,
}

/// What Tiptap's mark input rule found at the end of a line as its closing
/// marker was typed: offsets into that line.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RuleMatch {
    pub mark: Mark,
    pub opener: Range<usize>,
    pub content: Range<usize>,
    pub closer: Range<usize>,
}

impl RichText {
    pub fn plain(text: &str) -> Self {
        RichText { text: text.to_string(), marks: vec![Marks::NONE; text.len()] }
    }

    /// Text and marks from markdown: each line parsed on its own, as T3
    /// Code builds its document (a mark never crosses a line).
    pub fn from_markdown(markdown: &str) -> Self {
        let mut out = RichText::default();
        for (i, line) in markdown.split('\n').enumerate() {
            if i > 0 {
                out.text.push('\n');
                out.marks.push(Marks::NONE);
            }
            for span in parse_inline(line) {
                out.text.push_str(&span.text);
                out.marks.extend(std::iter::repeat_n(span.marks, span.text.len()));
            }
        }
        out
    }

    pub fn with_marks(text: String, marks: Vec<Marks>) -> Self {
        debug_assert_eq!(text.len(), marks.len());
        RichText { text, marks }
    }

    pub fn marks(&self) -> &[Marks] {
        &self.marks
    }

    pub fn marks_at(&self, byte: usize) -> Marks {
        self.marks.get(byte).copied().unwrap_or(Marks::NONE)
    }

    /// The marks text typed at `at` takes, as ProseMirror resolves them: at
    /// a line's start those of the character after it, elsewhere those of
    /// the character before.
    pub fn marks_for_insert(&self, at: usize) -> Marks {
        let at = at.min(self.text.len());
        let line_start = at == 0 || self.text.as_bytes()[at - 1] == b'\n';
        if line_start {
            if self.text.as_bytes().get(at).is_some_and(|b| *b != b'\n') { self.marks_at(at) } else { Marks::NONE }
        } else {
            self.marks_at(at - 1)
        }
    }

    /// Replace `range` with `text`, whose bytes take `marks`.
    pub fn replace_with(&mut self, range: Range<usize>, text: &str, marks: Vec<Marks>) {
        debug_assert_eq!(text.len(), marks.len());
        self.text.replace_range(range.clone(), text);
        self.marks.splice(range, marks);
    }

    /// True when any byte of `range` has `mark` (ProseMirror's
    /// `rangeHasMark`, which decides whether a toggle removes or adds).
    pub fn range_has(&self, range: Range<usize>, mark: Mark) -> bool {
        self.marks[range].iter().any(|m| m.has(mark))
    }

    pub fn add_mark(&mut self, range: Range<usize>, mark: Mark) {
        for (i, m) in self.marks[range.clone()].iter_mut().enumerate() {
            if self.text.as_bytes()[range.start + i] != b'\n' {
                *m = m.with(mark);
            }
        }
    }

    pub fn remove_mark(&mut self, range: Range<usize>, mark: Mark) {
        for m in &mut self.marks[range] {
            *m = m.without(mark);
        }
    }

    /// The runs of equal marks within `range`, in order.
    pub fn runs(&self, range: Range<usize>) -> Vec<(Range<usize>, Marks)> {
        let mut out: Vec<(Range<usize>, Marks)> = Vec::new();
        for i in range {
            let m = self.marks[i];
            match out.last_mut() {
                Some((r, last)) if *last == m && r.end == i => r.end = i + 1,
                _ => out.push((i..i + 1, m)),
            }
        }
        out
    }

    /// The markdown of the whole text.
    pub fn to_markdown(&self) -> String {
        let mut out = String::with_capacity(self.text.len() + 16);
        for run in self.markdown_runs() {
            out.push_str(&run.open);
            out.push_str(&self.text[run.start..run.start + run.len]);
            out.push_str(&run.close);
        }
        out
    }

    /// The runs the markdown is written from, line by line, newlines as
    /// runs of their own (T3 Code's `appendInlineRuns`, for text alone).
    pub fn markdown_runs(&self) -> Vec<MdRun> {
        let mut out = Vec::new();
        let mut line_start = 0;
        for (i, line) in self.text.split('\n').enumerate() {
            if i > 0 {
                // The newline between lines.
                out.push(MdRun { start: line_start - 1, len: 1, open: String::new(), close: String::new() });
            }
            self.line_runs(line_start, line, &mut out);
            line_start += line.len() + 1;
        }
        out
    }

    fn line_runs(&self, line_start: usize, line: &str, out: &mut Vec<MdRun>) {
        let line_range = line_start..line_start + line.len();
        // Children: runs of equal marks, boundary whitespace of a non-code
        // run split off so delimiters can move past it.
        let mut children: Vec<(Range<usize>, Marks)> = Vec::new();
        for (range, marks) in self.runs(line_range) {
            if marks.has(Mark::Code) {
                children.push((range, marks));
                continue;
            }
            let text = &self.text[range.clone()];
            let start = text.len() - text.trim_start().len();
            let end = start.max(text.trim_end().len());
            let mut offset = 0;
            for boundary in [start, end, text.len()] {
                if boundary > offset {
                    children.push((range.start + offset..range.start + boundary, marks));
                }
                offset = boundary;
            }
        }
        // Emphasis cannot open or close next to whitespace: a whitespace run
        // keeps a mark only with visible content on both sides.
        for mark in Mark::NESTING_ORDER {
            if mark == Mark::Code {
                continue;
            }
            for forward in [true, false] {
                let mut has_content = false;
                let n = children.len();
                for step in 0..n {
                    let ix = if forward { step } else { n - 1 - step };
                    let (range, marks) = &mut children[ix];
                    if !marks.has(mark) {
                        has_content = false;
                    } else if !marks.has(Mark::Code) && self.text[range.clone()].chars().all(char::is_whitespace) {
                        if !has_content {
                            *marks = marks.without(mark);
                        }
                    } else {
                        has_content = true;
                    }
                }
            }
        }
        // Longer shared marks surround shorter ones.
        let mut mark_ends: Vec<(Mark, usize)> = Vec::new();
        let mut ordered: Vec<Vec<Mark>> = vec![Vec::new(); children.len()];
        for ix in (0..children.len()).rev() {
            let marks = children[ix].1;
            for mark in Mark::NESTING_ORDER {
                if !marks.has(mark) {
                    mark_ends.retain(|(m, _)| *m != mark);
                } else if !mark_ends.iter().any(|(m, _)| *m == mark) {
                    mark_ends.push((mark, ix));
                }
            }
            let end_of = |mark: Mark| mark_ends.iter().find(|(m, _)| *m == mark).map(|(_, e)| *e).unwrap_or(0);
            let order_of = |mark: Mark| Mark::NESTING_ORDER.iter().position(|m| *m == mark).unwrap_or(0);
            let mut list: Vec<Mark> = marks.iter().collect();
            list.sort_by(|a, b| end_of(*b).cmp(&end_of(*a)).then(order_of(*a).cmp(&order_of(*b))));
            ordered[ix] = list;
        }
        for ix in 1..ordered.len() {
            let prev = ordered[ix - 1].clone();
            let marks = ordered[ix].clone();
            let mut retained: Vec<Mark> = Vec::new();
            for mark in prev {
                if !marks.contains(&mark) {
                    break;
                }
                retained.push(mark);
            }
            let rest: Vec<Mark> = marks.into_iter().filter(|m| !retained.contains(m)).collect();
            retained.extend(rest);
            ordered[ix] = retained;
        }
        let common = |left: &[Mark], right: &[Mark]| left.iter().zip(right).take_while(|(a, b)| a == b).count();
        let empty: Vec<Mark> = Vec::new();
        for (ix, (range, _)) in children.iter().enumerate() {
            let marks = &ordered[ix];
            let prev = if ix > 0 { &ordered[ix - 1] } else { &empty };
            let next = ordered.get(ix + 1).unwrap_or(&empty);
            let open: String = marks[common(marks, prev)..].iter().map(|m| m.delimiter()).collect();
            let close: String = marks[common(marks, next)..].iter().rev().map(|m| m.delimiter()).collect();
            out.push(MdRun { start: range.start, len: range.len(), open, close });
        }
        if children.is_empty() {
            out.push(MdRun { start: line_start, len: 0, open: String::new(), close: String::new() });
        }
    }

    /// The styled stretches and their markers (T3 Code's
    /// `collectStyledRanges`).
    pub fn styled_ranges(&self) -> Vec<StyledRange> {
        let mut ranges = Vec::new();
        let mut range: Option<StyledRange> = None;
        let mut open_depth: isize = 0;
        for run in self.markdown_runs() {
            if !run.open.is_empty() {
                let r = range.get_or_insert(StyledRange { from: run.start, to: run.start, markers: Vec::new() });
                r.markers.push(Marker { at: run.start, text: run.open.clone(), closing: false });
            }
            let Some(r) = range.as_mut() else { continue };
            r.to = run.start + run.len;
            if !run.close.is_empty() {
                r.markers.push(Marker { at: r.to, text: run.close.clone(), closing: true });
            }
            open_depth += run.open.len() as isize - run.close.len() as isize;
            if open_depth == 0 {
                ranges.extend(range.take());
            }
        }
        ranges
    }

    /// The markers to show for `selection` (T3 Code's
    /// `decorationsForSelection`): those of every styled range the caret is
    /// on, or a selection overlaps; sorted by position, a closer before an
    /// opener at the same one.
    pub fn markers_for(&self, selection: &Range<usize>) -> Vec<Marker> {
        let mut out = Vec::new();
        for range in self.styled_ranges() {
            let active = if selection.is_empty() {
                selection.start >= range.from && selection.start <= range.to
            } else {
                selection.start < range.to && selection.end > range.from
            };
            if active {
                out.extend(range.markers);
            }
        }
        out.sort_by(|a, b| a.at.cmp(&b.at).then(b.closing.cmp(&a.closing)));
        out
    }
}

/// What typing the character that ends `line` (the text before the caret on
/// its line, that character last) makes, by Tiptap's mark input rules in
/// T3 Code's order: bold (`**`, `__`), italic (`*`, `_`), strikethrough
/// (`~~`), then code (`` ` ``).
pub fn input_rule(line: &str) -> Option<RuleMatch> {
    [(Mark::Bold, "**"), (Mark::Bold, "__"), (Mark::Italic, "*"), (Mark::Italic, "_"), (Mark::Strike, "~~")]
        .into_iter()
        .find_map(|(mark, delimiter)| emphasis_rule(line, mark, delimiter))
        .or_else(|| code_rule(line))
}

/// `(?:^|\s)(D(?!\s+D)((?:[^d]+))D(?!\s+D))$`: the line ends with the
/// delimiter, before it content with none of the delimiter's character
/// and not all whitespace, before that the delimiter at the line's start
/// or after whitespace.
fn emphasis_rule(line: &str, mark: Mark, delimiter: &str) -> Option<RuleMatch> {
    let d = delimiter.as_bytes()[0];
    let closer_start = line.len().checked_sub(delimiter.len())?;
    if !line.ends_with(delimiter) {
        return None;
    }
    let content_start = line[..closer_start].bytes().rposition(|b| b == d).map(|p| p + 1).unwrap_or(0);
    let content = &line[content_start..closer_start];
    if content.is_empty() || content.chars().all(char::is_whitespace) {
        return None;
    }
    let opener_start = content_start.checked_sub(delimiter.len())?;
    if &line[opener_start..content_start] != delimiter {
        return None;
    }
    let before = line[..opener_start].chars().next_back();
    if before.is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    Some(RuleMatch { mark, opener: opener_start..content_start, content: content_start..closer_start, closer: closer_start..line.len() })
}

/// Tiptap's code finder: `` `([^`]+)`(?!`)$ ``, leftmost, and not right
/// after another backtick.
fn code_rule(line: &str) -> Option<RuleMatch> {
    let closer_start = line.len().checked_sub(1)?;
    if !line.ends_with('`') {
        return None;
    }
    let opener_start = line[..closer_start].rfind('`')?;
    if opener_start + 1 == closer_start {
        return None;
    }
    if opener_start > 0 && line.as_bytes()[opener_start - 1] == b'`' {
        return None;
    }
    Some(RuleMatch { mark: Mark::Code, opener: opener_start..opener_start + 1, content: opener_start + 1..closer_start, closer: closer_start..line.len() })
}

/// The one replacement that turns `old` into `new`: the range of `old` it
/// covers and the text that took its place (the common prefix and suffix
/// left aside, on character boundaries).
pub fn single_edit(old: &str, new: &str) -> (Range<usize>, String) {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let max_suffix = a.len().min(b.len()) - prefix;
    let mut suffix = a.iter().rev().zip(b.iter().rev()).take(max_suffix).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(old.len() - suffix) {
        suffix -= 1;
    }
    (prefix..old.len() - suffix, new[prefix..new.len() - suffix].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(text: &str) -> Vec<(String, Vec<Mark>)> {
        parse_inline(text).into_iter().map(|s| (s.text, s.marks.iter().collect())).collect()
    }

    fn plain(text: &str) -> Vec<(String, Vec<Mark>)> {
        vec![(text.to_string(), vec![])]
    }

    #[test]
    fn parses_bold_markers_into_styled_spans() {
        assert_eq!(
            spans("hello **bold** world"),
            vec![("hello ".into(), vec![]), ("bold".into(), vec![Mark::Bold]), (" world".into(), vec![])]
        );
    }

    #[test]
    fn preserves_unmatched_escaped_and_identifiers() {
        for text in ["plain text", "snake_case", "unmatched **", "** spaced **", "\\*literal\\*"] {
            assert_eq!(spans(text), plain(text), "{text}");
        }
    }

    #[test]
    fn renders_triple_markers_and_nested_styles() {
        assert_eq!(spans("***both***"), vec![("both".into(), vec![Mark::Bold, Mark::Italic])]);
        assert_eq!(
            spans("*a **b** c*"),
            vec![("a ".into(), vec![Mark::Italic]), ("b".into(), vec![Mark::Bold, Mark::Italic]), (" c".into(), vec![Mark::Italic])]
        );
        assert_eq!(
            spans("**a `code` c**"),
            vec![("a ".into(), vec![Mark::Bold]), ("code".into(), vec![Mark::Bold, Mark::Code]), (" c".into(), vec![Mark::Bold])]
        );
    }

    #[test]
    fn preserves_crossing_italic_and_bold() {
        assert_eq!(
            spans("*a**b*****c**"),
            vec![("a".into(), vec![Mark::Italic]), ("b".into(), vec![Mark::Bold, Mark::Italic]), ("c".into(), vec![Mark::Bold])]
        );
    }

    #[test]
    fn keeps_repeated_and_alternate_delimiters_literal_inside_a_mark() {
        let repeated = "*".repeat(10_000);
        assert_eq!(
            spans(&format!("{repeated}text{repeated}")),
            vec![(format!("{}text", &repeated[2..]), vec![Mark::Bold]), (repeated[2..].to_string(), vec![])]
        );
        let alternate = "__".repeat(5_000);
        assert_eq!(
            spans(&format!("**~~{alternate}text{alternate}~~**")),
            vec![(format!("{alternate}text{alternate}"), vec![Mark::Strike, Mark::Bold])]
        );
    }

    #[test]
    fn keeps_code_span_contents_literal() {
        assert_eq!(spans("`**not bold**`"), vec![("**not bold**".into(), vec![Mark::Code])]);
    }

    #[test]
    fn markdown_round_trips() {
        for md in [
            "hello **bold** world",
            "*a **b** c*",
            "**a `code` c**",
            "~~gone~~ and `x`",
            "line one\n**two**\n\nfour",
            "plain",
            "",
            "a **b** c\nd",
        ] {
            let rich = RichText::from_markdown(md);
            assert_eq!(rich.to_markdown(), md, "{md:?}");
            assert_eq!(rich.text.len(), rich.marks().len());
        }
    }

    #[test]
    fn serializer_moves_delimiters_past_boundary_whitespace() {
        let mut rich = RichText::plain("a  b");
        rich.add_mark(1..4, Mark::Bold);
        assert_eq!(rich.to_markdown(), "a  **b**");
        let mut rich = RichText::plain("ab ");
        rich.add_mark(0..3, Mark::Italic);
        assert_eq!(rich.to_markdown(), "*ab* ");
    }

    #[test]
    fn serializer_nests_longer_marks_outside() {
        let mut rich = RichText::plain("abc");
        rich.add_mark(0..3, Mark::Italic);
        rich.add_mark(1..2, Mark::Bold);
        assert_eq!(rich.to_markdown(), "*a**b**c*");
        let mut rich = RichText::plain("abc");
        rich.add_mark(0..2, Mark::Italic);
        rich.add_mark(1..3, Mark::Bold);
        assert_eq!(rich.to_markdown(), "*a**b*****c**");
    }

    #[test]
    fn styled_ranges_carry_their_markers() {
        let rich = RichText::from_markdown("x **a *b*** y");
        let ranges = rich.styled_ranges();
        assert_eq!(ranges.len(), 1);
        let r = &ranges[0];
        assert_eq!((r.from, r.to), (2, 5));
        let markers: Vec<(usize, &str, bool)> = r.markers.iter().map(|m| (m.at, m.text.as_str(), m.closing)).collect();
        assert_eq!(markers, vec![(2, "**", false), (4, "*", false), (5, "***", true)]);
        assert!(rich.markers_for(&(3..3)).len() == 3);
        assert!(rich.markers_for(&(1..1)).is_empty());
        assert!(rich.markers_for(&(6..6)).is_empty());
        assert_eq!(rich.markers_for(&(5..5)).len(), 3);
    }

    #[test]
    fn input_rules_match_the_typed_closer() {
        let m = input_rule("say **hi**").expect("bold");
        assert_eq!((m.mark, m.opener, m.content, m.closer), (Mark::Bold, 4..6, 6..8, 8..10));
        assert_eq!(input_rule("__hi__").map(|m| m.mark), Some(Mark::Bold));
        assert_eq!(input_rule("a *b*").map(|m| m.mark), Some(Mark::Italic));
        assert_eq!(input_rule("a _b_").map(|m| m.mark), Some(Mark::Italic));
        assert_eq!(input_rule("~~b~~").map(|m| m.mark), Some(Mark::Strike));
        let c = input_rule("run `ls`").expect("code");
        assert_eq!((c.mark, c.opener, c.content, c.closer), (Mark::Code, 4..5, 5..7, 7..8));
        assert_eq!(input_rule("x`y`").map(|m| m.mark), Some(Mark::Code));
        for text in ["** **", "***a***", "a**b**", "**a*", "``", "`a``", "snake_case_", "*  *"] {
            assert_eq!(input_rule(text), None, "{text:?}");
        }
    }

    #[test]
    fn insert_marks_follow_prosemirror() {
        let rich = RichText::from_markdown("**ab**\n*c*");
        assert_eq!(rich.marks_for_insert(2), Marks::of(Mark::Bold));
        assert_eq!(rich.marks_for_insert(0), Marks::of(Mark::Bold));
        assert_eq!(rich.marks_for_insert(3), Marks::of(Mark::Italic));
        assert_eq!(rich.marks_for_insert(4), Marks::of(Mark::Italic));
        let plain = RichText::from_markdown("a\n");
        assert_eq!(plain.marks_for_insert(2), Marks::NONE);
    }

    #[test]
    fn single_edit_finds_the_replacement() {
        assert_eq!(single_edit("hello", "hexllo"), (2..2, "x".into()));
        assert_eq!(single_edit("hello", "helo"), (3..4, "".into()));
        assert_eq!(single_edit("héllo", "hállo"), (1..3, "á".into()));
        assert_eq!(single_edit("aa", "aaa"), (2..2, "a".into()));
        assert_eq!(single_edit("", "x"), (0..0, "x".into()));
    }
}
