//! Selectable read-only text (Assistant chat), the way Zed's markdown element does it: every
//! text block registers its [`TextLayout`] while rendering. Mouse handlers map points to byte
//! offsets through those layouts, and the selection is drawn as a background highlight merged
//! into the block's style runs.
//!
//! A selection lives inside one message (`msg`) and may span several of its blocks. Drag selects,
//! a double click selects a word, a triple click selects the whole block; ⌘C copies.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{HighlightStyle, Pixels, Point, SharedString, TextLayout};

/// A position: (block index within the message, byte offset in the block's text).
type Pos = (usize, usize);

struct Block {
    msg: usize,
    block: usize,
    text: SharedString,
    layout: TextLayout,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Sel {
    msg: usize,
    anchor: Pos,
    head: Pos,
}

#[derive(Default)]
struct Inner {
    /// Blocks registered in the last rendered frame.
    blocks: Vec<Block>,
    sel: Option<Sel>,
    dragging: bool,
}

/// Shared selection state; cheap to clone (handles to the same state).
#[derive(Default, Clone)]
pub struct TextSel(Rc<RefCell<Inner>>);

pub fn selection_color() -> gpui::Hsla {
    crate::theme::selection().into()
}

impl TextSel {
    /// Start of a frame: forget the previous frame's layouts.
    pub fn begin_frame(&self) {
        self.0.borrow_mut().blocks.clear();
    }

    /// Records a block's layout (call with `StyledText::layout()` while rendering).
    pub fn register(&self, msg: usize, block: usize, text: SharedString, layout: TextLayout) {
        self.0.borrow_mut().blocks.push(Block {
            msg,
            block,
            text,
            layout,
        });
    }

    /// The selected byte range in block `block` of message `msg`, if any.
    pub fn range_in(&self, msg: usize, block: usize, len: usize) -> Option<Range<usize>> {
        let s = self.0.borrow().sel?;
        if s.msg != msg {
            return None;
        }
        let (a, b) = ordered(s.anchor, s.head);
        if block < a.0 || block > b.0 {
            return None;
        }
        let start = if block == a.0 { a.1.min(len) } else { 0 };
        let end = if block == b.0 { b.1.min(len) } else { len };
        (start < end).then_some(start..end)
    }

    pub fn is_dragging(&self) -> bool {
        self.0.borrow().dragging
    }

    pub fn clear(&self) {
        let mut inner = self.0.borrow_mut();
        inner.sel = None;
        inner.dragging = false;
    }

    pub fn end_drag(&self) {
        self.0.borrow_mut().dragging = false;
    }

    /// Mouse down: returns true if it landed on text (a selection was started).
    pub fn mouse_down(&self, position: Point<Pixels>, click_count: usize) -> bool {
        let mut inner = self.0.borrow_mut();
        let Some((i, ix)) = hit(&inner.blocks, position) else {
            inner.sel = None;
            inner.dragging = false;
            return false;
        };
        let b = &inner.blocks[i];
        let (msg, block) = (b.msg, b.block);
        let (anchor, head) = match click_count {
            1 => ((block, ix), (block, ix)),
            2 => {
                let r = word_at(&b.text, ix);
                ((block, r.start), (block, r.end))
            }
            _ => ((block, 0), (block, b.text.len())),
        };
        inner.sel = Some(Sel { msg, anchor, head });
        inner.dragging = click_count == 1;
        true
    }

    /// Drag: moves the head to the nearest position inside the same message.
    pub fn drag_to(&self, position: Point<Pixels>) {
        let mut inner = self.0.borrow_mut();
        let Some(sel) = inner.sel else {
            return;
        };
        if let Some(head) = nearest_in_message(&inner.blocks, sel.msg, position) {
            inner.sel = Some(Sel { head, ..sel });
        }
    }

    /// The selected text (blocks joined with a newline), or None if nothing is selected.
    pub fn selected_text(&self) -> Option<String> {
        let inner = self.0.borrow();
        let sel = inner.sel?;
        if sel.anchor == sel.head {
            return None;
        }
        let (a, b) = ordered(sel.anchor, sel.head);
        let mut blocks: Vec<&Block> = inner
            .blocks
            .iter()
            .filter(|bl| bl.msg == sel.msg && bl.block >= a.0 && bl.block <= b.0)
            .collect();
        blocks.sort_by_key(|bl| bl.block);
        let parts: Vec<&str> = blocks
            .iter()
            .filter_map(|bl| {
                let len = bl.text.len();
                let start = if bl.block == a.0 { a.1.min(len) } else { 0 };
                let end = if bl.block == b.0 { b.1.min(len) } else { len };
                bl.text.get(start..end)
            })
            .collect();
        let text = parts.join("\n");
        (!text.is_empty()).then_some(text)
    }
}

fn ordered(a: Pos, b: Pos) -> (Pos, Pos) {
    if a <= b { (a, b) } else { (b, a) }
}

/// Byte offset for a point inside a layout, snapped to a character boundary.
fn index_in(block: &Block, position: Point<Pixels>) -> usize {
    let ix = match block.layout.index_for_position(position) {
        Ok(ix) | Err(ix) => ix,
    };
    let mut ix = ix.min(block.text.len());
    while !block.text.is_char_boundary(ix) {
        ix -= 1;
    }
    ix
}

/// The block under the point and the byte offset there.
fn hit(blocks: &[Block], position: Point<Pixels>) -> Option<(usize, usize)> {
    blocks.iter().enumerate().find_map(|(i, b)| {
        b.layout
            .bounds()
            .contains(&position)
            .then(|| (i, index_in(b, position)))
    })
}

/// While dragging: above a block → its start, inside its rows → the offset there, below the last
/// block → the end of the message.
fn nearest_in_message(blocks: &[Block], msg: usize, position: Point<Pixels>) -> Option<Pos> {
    let mut mine: Vec<&Block> = blocks.iter().filter(|b| b.msg == msg).collect();
    mine.sort_by_key(|b| b.block);
    for b in &mine {
        let bounds = b.layout.bounds();
        if position.y < bounds.top() {
            return Some((b.block, 0));
        }
        if position.y <= bounds.bottom() {
            return Some((b.block, index_in(b, position)));
        }
    }
    mine.last().map(|b| (b.block, b.text.len()))
}

/// The word (letters, digits, `_`) around a byte offset; a single character otherwise.
fn word_at(text: &str, ix: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut ix = ix.min(text.len());
    while !text.is_char_boundary(ix) {
        ix -= 1;
    }
    let after = text[ix..].chars().next();
    let before = text[..ix].chars().next_back();
    let anchor_word = after.is_some_and(is_word) || before.is_some_and(is_word);
    if !anchor_word {
        let end = after.map_or(ix, |c| ix + c.len_utf8());
        return ix..end;
    }
    let start = text[..ix]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(ix, |(i, _)| i);
    let end = text[ix..]
        .char_indices()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(ix, |(i, c)| ix + i + c.len_utf8());
    start..end
}

/// Merges a selection into sorted, non-overlapping style runs (what `StyledText::with_highlights`
/// expects): the selected part keeps its run style and gets the selection background.
pub fn merge_selection(
    runs: Vec<(Range<usize>, HighlightStyle)>,
    selection: Option<Range<usize>>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(sel) = selection else {
        return runs;
    };
    let mut cuts: Vec<usize> = vec![sel.start, sel.end];
    for (r, _) in &runs {
        cuts.push(r.start);
        cuts.push(r.end);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::new();
    for w in cuts.windows(2) {
        let seg = w[0]..w[1];
        if seg.is_empty() {
            continue;
        }
        let run = runs
            .iter()
            .find(|(r, _)| r.start <= seg.start && seg.end <= r.end)
            .map(|(_, h)| *h);
        let selected = sel.start <= seg.start && seg.end <= sel.end;
        let style = match (run, selected) {
            (Some(h), true) => HighlightStyle {
                background_color: Some(selection_color()),
                ..h
            },
            (Some(h), false) => h,
            (None, true) => HighlightStyle {
                background_color: Some(selection_color()),
                ..Default::default()
            },
            (None, false) => continue,
        };
        out.push((seg, style));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_double_click_selects_a_word_and_the_selection_is_drawn_over_the_highlights() {
        let t = "Hello, wörld_2 x";
        assert_eq!(&t[word_at(t, 1)], "Hello");
        assert_eq!(&t[word_at(t, 9)], "wörld_2");
        assert_eq!(&t[word_at(t, 5)], "Hello");
        assert_eq!(&t[word_at(t, 6)], " ");

        let bold = HighlightStyle {
            font_weight: Some(gpui::FontWeight::BOLD),
            ..Default::default()
        };
        let merged = merge_selection(vec![(2..6, bold)], Some(4..8));
        let ranges: Vec<_> = merged.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [2..4, 4..6, 6..8]);
        assert!(merged[0].1.background_color.is_none());
        assert!(merged[1].1.background_color.is_some() && merged[1].1.font_weight.is_some());
        assert!(merged[2].1.background_color.is_some() && merged[2].1.font_weight.is_none());
        assert_eq!(merge_selection(vec![(2..6, bold)], None).len(), 1);
    }
}
