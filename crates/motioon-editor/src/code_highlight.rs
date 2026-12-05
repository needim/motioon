//! Syntax colors for the script and shader editor: the text is parsed with tree-sitter
//! (JavaScript for scripts, WESL, a superset of WGSL, for shaders) and the grammar's own
//! highlight query names the pieces. Scripts and shaders are a few hundred lines at most, so
//! the whole text is parsed again on every change (`KitHighlighter`, in gpui-kit's editor).

use std::ops::Range;
use std::sync::OnceLock;

use gpui::{HighlightStyle, SharedString};
use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory, Rope,
};
use tree_sitter::{Language, Parser, Query, QueryCursor, StreamingIterator};

/// The language of a code field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeLang {
    /// Scripts and expressions.
    JavaScript,
    /// Custom shaders.
    Wgsl,
    /// The storyboard: plain text, not colored.
    Markdown,
}

/// What a piece of code is, as far as its color goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    Comment,
    String,
    Number,
    Keyword,
    Function,
    Type,
    Constant,
    Property,
}

impl Syntax {
    /// The kind of a highlight query capture (`keyword.control.return` is a keyword); `None`
    /// for what keeps the text color (variables, punctuation, operators).
    fn of_capture(name: &str) -> Option<Syntax> {
        let head = name.split('.').next().unwrap_or(name);
        Some(match head {
            "comment" => Syntax::Comment,
            "string" | "embedded" => Syntax::String,
            "number" => Syntax::Number,
            "keyword" => Syntax::Keyword,
            "function" | "constructor" => Syntax::Function,
            "type" | "namespace" | "attribute" => Syntax::Type,
            "constant" if name.starts_with("constant.numeric") => Syntax::Number,
            "constant" => Syntax::Constant,
            "variable" if name == "variable.builtin" => Syntax::Constant,
            "variable" if name == "variable.other.member" => Syntax::Property,
            "property" => Syntax::Property,
            _ => return None,
        })
    }
}

struct Grammar {
    language: Language,
    query: Query,
}

fn grammar(lang: CodeLang) -> Option<&'static Grammar> {
    static JS: OnceLock<Option<Grammar>> = OnceLock::new();
    static WGSL: OnceLock<Option<Grammar>> = OnceLock::new();
    let (cell, language, source) = match lang {
        CodeLang::JavaScript => (
            &JS,
            Language::new(tree_sitter_javascript::LANGUAGE),
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ),
        CodeLang::Wgsl => (
            &WGSL,
            Language::new(tree_sitter_wesl::LANGUAGE),
            tree_sitter_wesl::HIGHLIGHTS_QUERY,
        ),
        CodeLang::Markdown => return None,
    };
    cell.get_or_init(|| {
        let query = Query::new(&language, source).ok()?;
        Some(Grammar { language, query })
    })
    .as_ref()
}

/// The colored pieces of `text`, in order and not overlapping. Where two patterns of the
/// query name the same text, the one written first in the query wins (as tree-sitter's own
/// highlighter does). Empty if the grammar can't be loaded.
pub fn highlight(lang: CodeLang, text: &str) -> Vec<(Range<usize>, Syntax)> {
    let Some(g) = grammar(lang) else {
        return Vec::new();
    };
    let mut parser = Parser::new();
    if parser.set_language(&g.language).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(text, None) else {
        return Vec::new();
    };
    let names = g.query.capture_names();
    let mut found: Vec<(usize, Range<usize>, Syntax)> = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&g.query, tree.root_node(), text.as_bytes());
    while let Some(m) = matches.next() {
        for c in m.captures {
            if let Some(kind) = Syntax::of_capture(names[c.index as usize]) {
                found.push((m.pattern_index, c.node.byte_range(), kind));
            }
        }
    }
    // Earlier patterns first; each byte keeps the first kind given to it.
    found.sort_by_key(|(pattern, range, _)| (*pattern, range.start));
    let mut byte_kind: Vec<Option<Syntax>> = vec![None; text.len()];
    for (_, range, kind) in found {
        for slot in &mut byte_kind[range] {
            if slot.is_none() {
                *slot = Some(kind);
            }
        }
    }
    let mut out: Vec<(Range<usize>, Syntax)> = Vec::new();
    for (i, kind) in byte_kind.into_iter().enumerate() {
        let Some(kind) = kind else {
            continue;
        };
        match out.last_mut() {
            Some((range, k)) if *k == kind && range.end == i => range.end = i + 1,
            _ => out.push((i..i + 1, kind)),
        }
    }
    out
}

/// The editor's colors in gpui-kit's code editor (`EditorState`), through its highlighter
/// seam: the kit's own highlighting needs its `tree-sitter` feature, which brings a second
/// tree-sitter, its own colors and no WGSL.
pub struct KitHighlighter {
    lang: CodeLang,
    pieces: Vec<(Range<usize>, Syntax)>,
}

impl KitHighlighter {
    /// For `EditorState::set_highlighter_factory`: `lang` whatever language name the state
    /// carries; nothing for Markdown, which is not colored.
    pub fn factory(lang: CodeLang) -> InputHighlighterFactory {
        std::rc::Rc::new(move |_: &str| {
            (lang != CodeLang::Markdown).then(|| {
                Box::new(KitHighlighter {
                    lang,
                    pieces: Vec::new(),
                }) as Box<dyn InputHighlighter>
            })
        })
    }
}

impl InputHighlighter for KitHighlighter {
    fn language(&self) -> SharedString {
        lang_name(self.lang).into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut gpui::Window,
        _: &mut gpui::Context<EditorState>,
    ) {
        self.pieces = highlight(self.lang, &text.to_string());
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        // The kit wants runs that cover all of `range`: the text color between the pieces.
        let mut out = Vec::new();
        let mut at = range.start;
        let first = self.pieces.partition_point(|(r, _)| r.end <= range.start);
        for (piece, kind) in &self.pieces[first..] {
            if piece.start >= range.end {
                break;
            }
            let (start, end) = (piece.start.max(range.start), piece.end.min(range.end));
            if start > at {
                out.push((at..start, HighlightStyle::default()));
            }
            let color: gpui::Hsla = crate::theme::syntax(*kind).into();
            out.push((
                start..end,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ));
            at = end;
        }
        if at < range.end {
            out.push((at..range.end, HighlightStyle::default()));
        }
        out
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// The name the kit's editor knows a language by: its editing rules (Enter indents one step
/// further after `(`, `[` or `{`) come from it; "text" has none, as prose should.
pub fn lang_name(lang: CodeLang) -> &'static str {
    match lang {
        CodeLang::JavaScript => "javascript",
        CodeLang::Wgsl => "wgsl",
        CodeLang::Markdown => "text",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(lang: CodeLang, text: &str) -> Vec<(&str, Syntax)> {
        highlight(lang, text)
            .into_iter()
            .map(|(r, k)| (&text[r], k))
            .collect()
    }

    #[test]
    fn a_script_has_keywords_strings_numbers_and_comments() {
        let found = kinds(
            CodeLang::JavaScript,
            "// hi\nconst a = \"x\" + 42;\nreturn a;",
        );
        for want in [
            ("// hi", Syntax::Comment),
            ("const", Syntax::Keyword),
            ("\"x\"", Syntax::String),
            ("42", Syntax::Number),
            ("return", Syntax::Keyword),
        ] {
            assert!(found.contains(&want), "{want:?} not in {found:?}");
        }
    }

    #[test]
    fn a_shader_has_keywords_types_and_functions() {
        let code = "fn effect(uv: vec2<f32>) -> vec4<f32> {\n  // tint\n  return vec4<f32>(uv, 0.5, 1.0);\n}";
        let found = kinds(CodeLang::Wgsl, code);
        for want in [
            ("fn", Syntax::Keyword),
            ("// tint", Syntax::Comment),
            ("return", Syntax::Keyword),
        ] {
            assert!(found.contains(&want), "{want:?} not in {found:?}");
        }
        assert!(found.iter().any(|(_, k)| *k == Syntax::Type), "{found:?}");
        assert!(
            found
                .iter()
                .any(|(t, k)| *t == "0.5" && *k == Syntax::Number),
            "{found:?}"
        );
    }

    #[test]
    fn the_kit_editor_gets_runs_covering_each_range_it_asks_for() {
        struct NoStyles;
        impl HighlightStyleResolver for NoStyles {
            fn style(&self, _: &str) -> Option<HighlightStyle> {
                None
            }
        }
        let code = "const a = 1; // one\nreturn a;";
        let h = KitHighlighter {
            lang: CodeLang::JavaScript,
            pieces: highlight(CodeLang::JavaScript, code),
        };
        for range in [0..code.len(), 3..15, 20..code.len(), 7..8] {
            let runs = h.styles(&range, &NoStyles);
            assert_eq!(
                runs.first().map(|r| r.0.start),
                Some(range.start),
                "{runs:?}"
            );
            assert_eq!(runs.last().map(|r| r.0.end), Some(range.end), "{runs:?}");
            assert!(
                runs.windows(2).all(|w| w[0].0.end == w[1].0.start),
                "{runs:?}"
            );
        }
        // "const" keeps the editor's keyword color.
        let keyword: gpui::Hsla = crate::theme::syntax(Syntax::Keyword).into();
        assert_eq!(h.styles(&(0..5), &NoStyles)[0].1.color, Some(keyword));
    }

    #[test]
    fn pieces_are_in_order_and_do_not_overlap() {
        let code = "const f = (x) => { return x * 2; } // done";
        let found = highlight(CodeLang::JavaScript, code);
        assert!(
            found.windows(2).all(|w| w[0].0.end <= w[1].0.start),
            "{found:?}"
        );
    }
}
