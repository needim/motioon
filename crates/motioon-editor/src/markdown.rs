//! A small markdown renderer for Assistant messages (pulldown-cmark → GPUI).
//!
//! Supported: paragraphs, headings, bulleted and numbered lists (nested), bold,
//! italic, strikethrough, inline code, code blocks, quotes, horizontal rules, tables and
//! links (as text). Markdown left incomplete while streaming also renders without errors.

use std::ops::Range;

use gpui::{
    AnyElement, FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, StyledText, div,
    prelude::*, px,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::text_select::{TextSel, merge_selection};
use crate::theme;

#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

/// Styled line: text and style ranges.
#[derive(Default)]
struct Inline {
    text: String,
    runs: Vec<(Range<usize>, Style)>,
}

impl Inline {
    fn push(&mut self, s: &str, style: Style) {
        let start = self.text.len();
        self.text.push_str(s);
        if style != Style::default() && !s.is_empty() {
            self.runs.push((start..self.text.len(), style));
        }
    }

    fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

enum Block {
    Para(Inline),
    Heading(u8, Inline),
    Item {
        depth: usize,
        marker: String,
        body: Inline,
    },
    Code(String),
    Quote(Inline),
    Rule,
    /// A table: its header cells and its rows of cells.
    Table {
        head: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
    },
}

/// A table being read: its header, its rows, the row being read.
#[derive(Default)]
struct TableAcc {
    head: Vec<Inline>,
    rows: Vec<Vec<Inline>>,
    row: Vec<Inline>,
    in_head: bool,
}

/// Splits markdown into blocks.
fn parse(src: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut style = Style::default();
    let mut cur = Inline::default();
    // List stack: the next number if numbered.
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut item_marker: Option<(usize, String)> = None;
    let mut heading: Option<u8> = None;
    let mut quote = 0usize;
    let mut code: Option<String> = None;
    let mut table: Option<TableAcc> = None;

    let flush = |blocks: &mut Vec<Block>,
                 cur: &mut Inline,
                 item: &mut Option<(usize, String)>,
                 heading: Option<u8>,
                 quote: usize| {
        let body = std::mem::take(cur);
        if let Some((depth, marker)) = item.take() {
            blocks.push(Block::Item {
                depth,
                marker,
                body,
            });
        } else if body.is_empty() {
        } else if let Some(level) = heading {
            blocks.push(Block::Heading(level, body));
        } else if quote > 0 {
            blocks.push(Block::Quote(body));
        } else {
            blocks.push(Block::Para(body));
        }
    };

    for ev in Parser::new_ext(src, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES) {
        match ev {
            Event::Start(Tag::Table(_)) => {
                flush(&mut blocks, &mut cur, &mut item_marker, heading, quote);
                table = Some(TableAcc::default());
            }
            Event::Start(Tag::TableHead) => {
                if let Some(t) = table.as_mut() {
                    t.in_head = true;
                }
            }
            Event::Start(Tag::TableCell) => cur = Inline::default(),
            Event::End(TagEnd::TableCell) => {
                if let Some(t) = table.as_mut() {
                    t.row.push(std::mem::take(&mut cur));
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(t) = table.as_mut() {
                    t.head = std::mem::take(&mut t.row);
                    t.in_head = false;
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(t) = table.as_mut()
                    && !t.in_head
                {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            Event::End(TagEnd::Table) => {
                if let Some(t) = table.take() {
                    blocks.push(Block::Table {
                        head: t.head,
                        rows: t.rows,
                    });
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    _ => 3,
                })
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut blocks, &mut cur, &mut item_marker, heading, quote);
                heading = None;
            }
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => {
                // A paragraph inside a list item does not end the item (loose lists).
                if item_marker.is_none() {
                    flush(&mut blocks, &mut cur, &mut item_marker, heading, quote);
                } else if !cur.text.is_empty() {
                    cur.push("\n", Style::default());
                }
            }
            Event::Start(Tag::List(start)) => {
                // If the item has text, write it before moving into the nested list.
                if item_marker.is_some() {
                    flush(&mut blocks, &mut cur, &mut item_marker, heading, quote);
                }
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                let depth = lists.len().saturating_sub(1);
                let marker = match lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}.");
                        *n += 1;
                        m
                    }
                    _ => "•".to_string(),
                };
                item_marker = Some((depth, marker));
            }
            Event::End(TagEnd::Item) => {
                if item_marker.is_some() {
                    let t = cur.text.trim_end().len();
                    cur.text.truncate(t);
                    flush(&mut blocks, &mut cur, &mut item_marker, heading, quote);
                }
            }
            Event::Start(Tag::BlockQuote(_)) => quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => quote = quote.saturating_sub(1),
            Event::Start(Tag::CodeBlock(_)) => code = Some(String::new()),
            Event::End(TagEnd::CodeBlock) => {
                if let Some(c) = code.take() {
                    blocks.push(Block::Code(c.trim_end().to_string()));
                }
            }
            Event::Start(Tag::Strong) => style.bold = true,
            Event::End(TagEnd::Strong) => style.bold = false,
            Event::Start(Tag::Emphasis) => style.italic = true,
            Event::End(TagEnd::Emphasis) => style.italic = false,
            Event::Start(Tag::Strikethrough) => style.strike = true,
            Event::End(TagEnd::Strikethrough) => style.strike = false,
            Event::Start(Tag::Link { .. }) => style.link = true,
            Event::End(TagEnd::Link) => style.link = false,
            Event::Text(t) => match &mut code {
                Some(c) => c.push_str(&t),
                None => cur.push(&t, style),
            },
            Event::Code(t) => cur.push(
                &t,
                Style {
                    code: true,
                    ..style
                },
            ),
            Event::SoftBreak => cur.push(" ", style),
            Event::HardBreak => cur.push("\n", style),
            Event::Rule => {
                flush(&mut blocks, &mut cur, &mut item_marker, heading, quote);
                blocks.push(Block::Rule);
            }
            _ => {}
        }
    }
    flush(&mut blocks, &mut cur, &mut item_marker, heading, quote);
    blocks
}

/// Selection context for a rendered message: the shared state and the message index.
#[derive(Clone, Copy)]
pub struct Selectable<'a> {
    pub sel: &'a TextSel,
    pub msg: usize,
}

/// Styled, selectable text: applies the selection highlight and registers the layout.
pub fn selectable_text(
    text: String,
    runs: Vec<(Range<usize>, HighlightStyle)>,
    select: Option<Selectable>,
    block: usize,
) -> StyledText {
    let range = select.and_then(|s| s.sel.range_in(s.msg, block, text.len()));
    let text = gpui::SharedString::from(text);
    let st = StyledText::new(text.clone()).with_highlights(merge_selection(runs, range));
    if let Some(s) = select {
        s.sel.register(s.msg, block, text, st.layout().clone());
    }
    st
}

fn styled(inline: Inline, select: Option<Selectable>, block: usize) -> StyledText {
    let highlights: Vec<(Range<usize>, HighlightStyle)> = inline
        .runs
        .into_iter()
        .map(|(range, s)| {
            let mut h = HighlightStyle::default();
            if s.bold {
                h.font_weight = Some(FontWeight::SEMIBOLD);
                h.color = Some(theme::fg().into());
            }
            if s.italic {
                h.font_style = Some(FontStyle::Italic);
            }
            if s.strike {
                h.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                });
            }
            if s.code {
                h.color = Some(theme::accent_text().into());
                h.background_color = Some(theme::raised().into());
            }
            if s.link {
                h.color = Some(theme::accent_text().into());
            }
            (range, h)
        })
        .collect();
    selectable_text(inline.text, highlights, select, block)
}

/// `src` as plain text on one line, its marks (`**`, `_`, `` ` ``, `#`, links) taken out: for a
/// line that shows what the agent said in passing, where markdown is not drawn.
pub fn plain(src: &str) -> String {
    let mut out = String::new();
    for event in Parser::new_ext(src, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES) {
        match event {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(
                TagEnd::Paragraph | TagEnd::Item | TagEnd::Heading(_) | TagEnd::TableCell,
            ) => out.push(' '),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Renders markdown text. `caret`: cursor appended at the end while streaming.
pub fn render(src: &str, caret: Option<&str>, select: Option<Selectable>) -> AnyElement {
    let mut blocks = parse(src);
    if let Some(c) = caret {
        // Append the cursor to the end of the last text block (otherwise a new paragraph).
        match blocks.last_mut() {
            Some(
                Block::Para(i)
                | Block::Heading(_, i)
                | Block::Quote(i)
                | Block::Item { body: i, .. },
            ) => i.push(c, Style::default()),
            _ => {
                let mut i = Inline::default();
                i.push(c, Style::default());
                blocks.push(Block::Para(i));
            }
        }
    }
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(theme::fg2())
        .children(blocks.into_iter().enumerate().map(|(n, b)| {
            let styled = |i: Inline| styled(i, select, n);
            match b {
                Block::Para(i) => div().cursor_text().child(styled(i)).into_any_element(),
                Block::Heading(level, i) => div()
                    .mt(px(if level == 1 { 4. } else { 2. }))
                    .text_size(px(match level {
                        1 => 16.,
                        2 => 14.5,
                        _ => 13.5,
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::fg())
                    .cursor_text()
                    .child(styled(i))
                    .into_any_element(),
                Block::Item {
                    depth,
                    marker,
                    body,
                } => div()
                    .flex()
                    .gap(px(8.))
                    .pl(px(4. + depth as f32 * 16.))
                    .mt(px(-4.))
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(14.))
                            .text_color(theme::faint())
                            .child(marker),
                    )
                    .child(div().flex_1().min_w_0().cursor_text().child(styled(body)))
                    .into_any_element(),
                Block::Quote(i) => div()
                    .pl(px(10.))
                    .border_l_2()
                    .border_color(theme::border())
                    .text_color(theme::muted())
                    .cursor_text()
                    .child(styled(i))
                    .into_any_element(),
                Block::Code(c) => div()
                    .p(px(10.))
                    .rounded(px(theme::RADIUS))
                    .bg(theme::card())
                    .border_1()
                    .border_color(theme::border())
                    .font_family(theme::MONO)
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(theme::fg2())
                    .cursor_text()
                    .child(selectable_text(c, Vec::new(), select, n))
                    .into_any_element(),
                Block::Rule => div().h(px(1.)).bg(theme::border()).into_any_element(),
                // Columns of equal width; each cell wraps in its column. Cells get block ids of
                // their own, so their text can be selected too.
                Block::Table { head, rows } => {
                    let cell = |i: Inline, id: usize, header: bool| {
                        div()
                            .flex_1()
                            .flex_basis(px(0.))
                            .min_w_0()
                            .px(px(8.))
                            .py(px(5.))
                            .when(header, |d| {
                                d.text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::fg())
                            })
                            .cursor_text()
                            .child(self::styled(i, select, id))
                    };
                    let base = 1_000 + n * 1_000;
                    div()
                        .flex()
                        .flex_col()
                        .rounded(px(theme::RADIUS))
                        .border_1()
                        .border_color(theme::border())
                        .overflow_hidden()
                        .child(
                            div().flex().bg(theme::card()).children(
                                head.into_iter()
                                    .enumerate()
                                    .map(|(c, i)| cell(i, base + c, true)),
                            ),
                        )
                        .children(rows.into_iter().enumerate().map(|(r, row)| {
                            div()
                                .flex()
                                .border_t_1()
                                .border_color(theme::border())
                                .children(
                                    row.into_iter()
                                        .enumerate()
                                        .map(|(c, i)| cell(i, base + (r + 1) * 40 + c, false)),
                                )
                        }))
                        .into_any_element()
                }
            }
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_in_passing_shows_the_words_without_their_marks() {
        assert_eq!(
            plain("**Sound:** as you chose, _no_ music"),
            "Sound: as you chose, no music"
        );
        assert_eq!(plain("## Done"), "Done");
        assert_eq!(
            plain("- use `apply_ops` [here](https://example.com)"),
            "use apply_ops here"
        );
        assert_eq!(plain("   "), "");
    }

    #[test]
    fn an_answer_reads_as_paragraphs_list_items_and_code() {
        let src = "Intro **bold** and `code`.\n\n**New design (5 s):**\n- **0.2 s:** label\n- nested\n  1. one\n  2. two\n\n```\nlet x = 1;\n```\n";
        let b = parse(src);
        let kinds: Vec<&str> = b
            .iter()
            .map(|b| match b {
                Block::Para(_) => "p",
                Block::Heading(..) => "h",
                Block::Item { .. } => "li",
                Block::Code(_) => "code",
                Block::Quote(_) => "q",
                Block::Rule => "hr",
                Block::Table { .. } => "table",
            })
            .collect();
        assert_eq!(kinds, ["p", "p", "li", "li", "li", "li", "code"]);
        let Block::Para(p) = &b[0] else { panic!() };
        assert_eq!(p.text, "Intro bold and code.");
        assert_eq!(p.runs.len(), 2);
        let Block::Item {
            depth,
            marker,
            body,
        } = &b[4]
        else {
            panic!()
        };
        assert_eq!(
            (*depth, marker.as_str(), body.text.as_str()),
            (1, "1.", "one")
        );
        // Bold text left incomplete while streaming does not crash.
        assert!(!parse("**half").is_empty());
    }

    #[test]
    fn a_table_reads_as_its_header_and_rows() {
        let b = parse(
            "Two versions:\n\n| | Made | Formats |\n|---|---|---|\n| **Version 2** | 13.11 | 9:16, 1:1 |\n| Version 1 | 12.11 | 9:16 |\n\nPick one.",
        );
        assert_eq!(b.len(), 3);
        let Block::Table { head, rows } = &b[1] else {
            panic!("not a table")
        };
        assert_eq!(
            head.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            ["", "Made", "Formats"]
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0][0].text.as_str(), rows[0][0].runs.len()),
            ("Version 2", 1)
        );
        assert_eq!(rows[1][2].text, "9:16");
    }
}
