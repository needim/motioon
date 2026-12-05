//! Small calculator for inspector fields: `10+20`, `540 - 12*2`, `(1,5 + 2) / 3`.
//!
//! The four operations, parentheses, unary minus/plus; decimal separator is a dot or a comma.
//! Units next to numbers (`%`, `°`, `s`, `px`) are ignored.

/// Evaluates the expression; `None` if invalid.
pub fn eval(src: &str) -> Option<f64> {
    let cleaned: String = src
        .replace("px", "")
        .chars()
        .filter(|c| !matches!(c, '%' | '°' | 's' | ' ' | '\t'))
        .map(|c| match c {
            ',' => '.',
            '×' => '*',
            '÷' => '/',
            '−' => '-',
            c => c,
        })
        .collect();
    let mut p = Parser {
        s: cleaned.as_bytes(),
        i: 0,
    };
    let v = p.expr()?;
    (p.i == p.s.len() && v.is_finite()).then_some(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    // expr := term (('+' | '-') term)*
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.i += 1;
            let r = self.term()?;
            v = if op == b'+' { v + r } else { v - r };
        }
        Some(v)
    }

    // term := factor (('*' | '/') factor)*
    fn term(&mut self) -> Option<f64> {
        let mut v = self.factor()?;
        while let Some(op @ (b'*' | b'/')) = self.peek() {
            self.i += 1;
            let r = self.factor()?;
            v = if op == b'*' { v * r } else { v / r };
        }
        Some(v)
    }

    // factor := ('-' | '+') factor | '(' expr ')' | number
    fn factor(&mut self) -> Option<f64> {
        match self.peek()? {
            b'-' => {
                self.i += 1;
                Some(-self.factor()?)
            }
            b'+' => {
                self.i += 1;
                self.factor()
            }
            b'(' => {
                self.i += 1;
                let v = self.expr()?;
                (self.peek()? == b')').then(|| self.i += 1)?;
                Some(v)
            }
            _ => {
                let start = self.i;
                while matches!(self.peek(), Some(b'0'..=b'9' | b'.')) {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[start..self.i])
                    .ok()?
                    .parse()
                    .ok()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::eval;

    #[test]
    fn a_sum_typed_in_a_field_is_worked_out_and_a_broken_one_is_refused() {
        assert_eq!(eval("10+20"), Some(30.0));
        assert_eq!(eval(" 540 - 12*2 "), Some(516.0));
        assert_eq!(eval("(1,5 + 2) / 7"), Some(0.5));
        assert_eq!(eval("-4*-2"), Some(8.0));
        assert_eq!(eval("100%"), Some(100.0));
        assert_eq!(eval("0,7s"), Some(0.7));
        assert_eq!(eval("12px*2"), Some(24.0));
        assert_eq!(eval("45°"), Some(45.0));
        assert_eq!(eval(""), None);
        assert_eq!(eval("10+"), None);
        assert_eq!(eval("abc"), None);
        assert_eq!(eval("1/0"), None);
        assert_eq!(eval("(2+3"), None);
    }
}
