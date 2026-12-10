// SPDX-License-Identifier: CC0-1.0

//! Types in canonical text form.
//!
//! The text form is the type syntax of the human-readable encoding, limited
//! so that a complete Simplicity type has exactly one spelling:
//!
//! ```text
//! type    := operand | operand "+" operand | operand "*" operand
//! operand := atom | operand "?"
//! atom    := "1" | "2" | "2^" N | "(" type ")"
//! ```
//!
//! A word is written as `2` or `2^N`, using the largest word that fits. Any
//! other sum with a unit on the left, `1 + A`, is written `A?`. Every other
//! sum or product that is an operand is in parentheses. There is no
//! whitespace.

use std::fmt;
use std::sync::Arc;

use simplicity::types::Final;

/// How deep parentheses may nest.
const MAX_DEPTH: usize = 64;

/// Error parsing a type in canonical text form.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeTextError {
    /// The text is not a type.
    Syntax {
        /// Byte offset where the text stops being a type.
        position: usize,
    },
    /// The text has a word `2^N` where `N` is not a power of two, or is too
    /// large.
    WordSize,
    /// Parentheses are nested too deeply.
    TooDeep,
    /// The text is a type, but not in canonical form.
    NotCanonical {
        /// The canonical form of the type.
        canonical: String,
    },
}

impl fmt::Display for TypeTextError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            TypeTextError::Syntax { position } => write!(f, "not a type at byte {}", position),
            TypeTextError::WordSize => f.write_str("word size is not a power of two that fits"),
            TypeTextError::TooDeep => f.write_str("parentheses are nested too deeply"),
            TypeTextError::NotCanonical { canonical } => {
                write!(
                    f,
                    "type is not in canonical form; write it as {}",
                    canonical
                )
            }
        }
    }
}

impl std::error::Error for TypeTextError {}

/// Parses a type in canonical text form.
pub(crate) fn parse(text: &str) -> Result<Arc<Final>, TypeTextError> {
    let mut parser = Parser {
        text: text.as_bytes(),
        position: 0,
    };
    let ty = parser.ty(0)?;
    if parser.position != text.len() {
        return Err(parser.syntax());
    }
    let canonical = write(&ty);
    if canonical != text {
        return Err(TypeTextError::NotCanonical { canonical });
    }
    Ok(ty)
}

/// Writes a type in canonical text form.
pub(crate) fn write(ty: &Final) -> String {
    let mut s = String::new();
    write_type(ty, &mut s);
    s
}

fn write_type(ty: &Final, s: &mut String) {
    if ty.is_unit() {
        s.push('1');
    } else if let Some(n) = ty.as_word() {
        if n == 0 {
            s.push('2');
        } else {
            s.push_str(&format!("2^{}", 1u64 << n));
        }
    } else if let Some((left, right)) = ty.as_sum() {
        if left.is_unit() {
            write_operand(right, s);
            s.push('?');
        } else {
            write_operand(left, s);
            s.push('+');
            write_operand(right, s);
        }
    } else if let Some((left, right)) = ty.as_product() {
        write_operand(left, s);
        s.push('*');
        write_operand(right, s);
    } else {
        unreachable!("a final type is unit, a sum or a product")
    }
}

fn write_operand(ty: &Final, s: &mut String) {
    if ty.is_unit() || ty.as_word().is_some() || is_option(ty) {
        write_type(ty, s);
    } else {
        s.push('(');
        write_type(ty, s);
        s.push(')');
    }
}

/// Whether the type is `1 + A`, which is written `A?`.
fn is_option(ty: &Final) -> bool {
    ty.as_sum().is_some_and(|(left, _)| left.is_unit())
}

struct Parser<'a> {
    text: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn syntax(&self) -> TypeTextError {
        TypeTextError::Syntax {
            position: self.position,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.position).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn ty(&mut self, depth: usize) -> Result<Arc<Final>, TypeTextError> {
        let left = self.operand(depth)?;
        if self.eat(b'+') {
            Ok(Final::sum(left, self.operand(depth)?))
        } else if self.eat(b'*') {
            Ok(Final::product(left, self.operand(depth)?))
        } else {
            Ok(left)
        }
    }

    fn operand(&mut self, depth: usize) -> Result<Arc<Final>, TypeTextError> {
        let mut ty = self.atom(depth)?;
        while self.eat(b'?') {
            ty = Final::sum(Final::unit(), ty);
        }
        Ok(ty)
    }

    fn atom(&mut self, depth: usize) -> Result<Arc<Final>, TypeTextError> {
        if self.eat(b'(') {
            if depth == MAX_DEPTH {
                return Err(TypeTextError::TooDeep);
            }
            let ty = self.ty(depth + 1)?;
            if !self.eat(b')') {
                return Err(self.syntax());
            }
            Ok(ty)
        } else if self.eat(b'1') {
            Ok(Final::unit())
        } else if self.eat(b'2') {
            if self.eat(b'^') {
                self.word()
            } else {
                Ok(Final::two_two_n(0).expect("2 is a word"))
            }
        } else {
            Err(self.syntax())
        }
    }

    /// The `N` of `2^N`.
    fn word(&mut self) -> Result<Arc<Final>, TypeTextError> {
        let start = self.position;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.position += 1;
        }
        let digits = &self.text[start..self.position];
        if digits.is_empty() {
            return Err(self.syntax());
        }
        let bits = std::str::from_utf8(digits)
            .expect("ASCII digits")
            .parse::<u64>()
            .map_err(|_| TypeTextError::WordSize)?;
        if !bits.is_power_of_two() {
            return Err(TypeTextError::WordSize);
        }
        // The exponent of a power of two below 2^64 is below 64.
        Final::two_two_n(bits.trailing_zeros() as usize).map_err(|_| TypeTextError::WordSize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for text in [
            "1",
            "2",
            "2^2",
            "2^256",
            "2?",
            "2^256?",
            "2^256??",
            "(2*1)?",
            "2^256*2^32",
            "2*1",
            "2+1",
            "2^256?*2^512",
            "2+(2^8*2^64?)",
            "(2^8+2^16)?+2?",
        ] {
            let ty = parse(text).unwrap();
            assert_eq!(write(&ty), text);
        }
        assert_eq!(parse("2^256").unwrap(), Final::two_two_n(8).unwrap());
        assert_eq!(
            parse("2^256?").unwrap(),
            Final::sum(Final::unit(), Final::two_two_n(8).unwrap())
        );
    }

    #[test]
    fn rejects() {
        for text in [
            "", "3", "2^", "(2", "2)", "2 * 2", "2*2*2", "x", "1++1", "?", "?2", "2+?",
        ] {
            assert!(
                matches!(parse(text), Err(TypeTextError::Syntax { .. })),
                "{}",
                text
            );
        }
        for text in ["2^3", "2^0", "2^18446744073709551616", "2^4294967296"] {
            assert_eq!(parse(text), Err(TypeTextError::WordSize), "{}", text);
        }
        for (text, canonical) in [
            ("2*2", "2^2"),
            ("2^128*2^128", "2^256"),
            ("(2)", "2"),
            ("2^1", "2"),
            ("((1+1))", "2"),
            ("1?", "2"),
            ("1+2", "2?"),
            ("1+2^256", "2^256?"),
            ("(2^256)?", "2^256?"),
            ("(2?)?", "2??"),
            ("(2?)*2", "2?*2"),
            ("2^0256", "2^256"),
        ] {
            assert_eq!(
                parse(text),
                Err(TypeTextError::NotCanonical {
                    canonical: canonical.to_owned()
                }),
                "{}",
                text
            );
        }
        let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
        assert_eq!(parse(&deep), Err(TypeTextError::TooDeep));
    }
}
