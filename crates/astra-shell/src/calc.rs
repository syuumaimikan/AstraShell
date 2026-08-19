//! Recursive-descent arithmetic for the launcher's calculator mode.

/// Evaluate `+ - * / % ^`, parentheses and unary minus. `None` on any syntax error.
pub fn eval(input: &str) -> Option<f64> {
    let tokens: Vec<char> = input.chars().filter(|c| !c.is_whitespace()).collect();
    let mut parser = Parser { tokens, position: 0 };
    let value = parser.expression()?;
    parser.finished().then_some(value)
}

struct Parser {
    tokens: Vec<char>,
    position: usize,
}

impl Parser {
    fn finished(&self) -> bool {
        self.position == self.tokens.len()
    }

    fn peek(&self) -> Option<char> {
        self.tokens.get(self.position).copied()
    }

    fn eat(&mut self, expected: char) -> bool {
        let matched = self.peek() == Some(expected);
        self.position += usize::from(matched);
        matched
    }

    fn expression(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        loop {
            if self.eat('+') {
                value += self.term()?;
            } else if self.eat('-') {
                value -= self.term()?;
            } else {
                return Some(value);
            }
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        loop {
            if self.eat('*') {
                value *= self.power()?;
            } else if self.eat('/') {
                let divisor = self.power()?;
                if divisor == 0.0 {
                    return None;
                }
                value /= divisor;
            } else if self.eat('%') {
                let divisor = self.power()?;
                if divisor == 0.0 {
                    return None;
                }
                value %= divisor;
            } else {
                return Some(value);
            }
        }
    }

    /// Right-associative, so `2^3^2` is 512.
    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if self.eat('^') {
            return Some(base.powf(self.power()?));
        }
        Some(base)
    }

    fn unary(&mut self) -> Option<f64> {
        if self.eat('-') {
            return Some(-self.unary()?);
        }
        self.eat('+');
        self.atom()
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat('(') {
            let value = self.expression()?;
            return self.eat(')').then_some(value);
        }

        let start = self.position;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.position += 1;
        }
        (start != self.position)
            .then(|| self.tokens[start..self.position].iter().collect::<String>())?
            .parse()
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_precedence_and_parentheses() {
        assert_eq!(eval("1 + 2 * 3"), Some(7.0));
        assert_eq!(eval("(1 + 2) * 3"), Some(9.0));
        assert_eq!(eval("2^3^2"), Some(512.0));
        assert_eq!(eval("-4 + 10"), Some(6.0));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(eval("1 +"), None);
        assert_eq!(eval("1/0"), None);
        assert_eq!(eval("hello"), None);
        assert_eq!(eval("(1 + 2"), None);
    }
}
