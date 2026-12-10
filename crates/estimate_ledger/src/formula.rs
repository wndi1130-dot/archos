use crate::{Error, Result, ensure, require};
use num_bigint::{BigInt, Sign};
use std::collections::HashMap;

#[derive(Clone)]
struct Fraction {
    top: BigInt,
    bottom: BigInt,
}
impl Fraction {
    fn decimal(text: &str) -> Result<Self> {
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let coefficient = format!("{whole}{fraction}")
            .parse()
            .map_err(|_| Error::invalid("invalid decimal"))?;
        Ok(Self {
            top: coefficient,
            bottom: BigInt::from(10).pow(fraction.len() as u32),
        })
    }
    fn combine(self, r: Self, op: char) -> Result<Self> {
        let (top, bottom) = match op {
            '+' => (
                self.top * &r.bottom + r.top * &self.bottom,
                self.bottom * r.bottom,
            ),
            '-' => (
                self.top * &r.bottom - r.top * &self.bottom,
                self.bottom * r.bottom,
            ),
            '*' => (self.top * r.top, self.bottom * r.bottom),
            '/' => {
                require(r.top != BigInt::ZERO, "division by zero")?;
                (self.top * r.bottom, self.bottom * r.top)
            }
            _ => return Err(Error::invalid("invalid operator")),
        };
        if bottom.sign() == Sign::Minus {
            Ok(Self {
                top: -top,
                bottom: -bottom,
            })
        } else {
            Ok(Self { top, bottom })
        }
    }
    fn rounded(self, digits: u32, half_up: bool) -> Result<String> {
        let scale = BigInt::from(10).pow(digits);
        let n = BigInt::from(self.top.magnitude().clone()) * &scale;
        let mut coefficient = &n / &self.bottom;
        if half_up && (n % &self.bottom) * 2 >= self.bottom {
            coefficient += 1;
        }
        require(
            coefficient < BigInt::from(10).pow(15) * scale,
            "result outside quantity bounds",
        )?;
        if coefficient == BigInt::ZERO {
            return Ok("0".into());
        }
        let mut text = format!("{:0>width$}", coefficient, width = digits as usize + 1);
        if digits > 0 {
            text.insert(text.len() - digits as usize, '.');
            text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
        }
        if self.top.sign() == Sign::Minus {
            text.insert(0, '-');
        }
        Ok(text)
    }
}
#[derive(Clone)]
enum Token {
    Number(Fraction),
    Name(String),
    Operator(char),
}
#[derive(Clone)]
pub(crate) struct Program {
    tokens: Vec<Token>,
    pub names: Vec<String>,
}
fn priority(c: char) -> u8 {
    match c {
        '+' | '-' => 1,
        '*' | '/' => 2,
        _ => 3,
    }
}
impl Program {
    pub fn parse(s: &str) -> Result<Self> {
        require(
            (1..=400).contains(&s.chars().count()),
            "invalid formula length",
        )?;
        let mut input = s.char_indices().peekable();
        let mut tokens = vec![];
        let mut names = vec![];
        let mut operators = vec![];
        let mut expecting = true;
        let mut depth = 0;
        while let Some((start, c)) = input.next() {
            match c {
                ' ' => continue,
                '0'..='9' => {
                    require(expecting, "operator required")?;
                    while input.next_if(|(_, v)| v.is_ascii_digit()).is_some() {}
                    let whole_end = input.peek().map_or(s.len(), |(i, _)| *i);
                    require(
                        s[start..whole_end].trim_start_matches('0').len() <= 12,
                        "literal outside bounds",
                    )?;
                    if input.next_if(|(_, v)| *v == '.').is_some() {
                        let mut places = 0;
                        while input.next_if(|(_, v)| v.is_ascii_digit()).is_some() {
                            places += 1;
                        }
                        require(
                            (1..=crate::takeoff::MAX_DIGITS).contains(&places),
                            "literal outside bounds",
                        )?;
                    }
                    let end = input.peek().map_or(s.len(), |(i, _)| *i);
                    tokens.push(Token::Number(Fraction::decimal(&s[start..end])?));
                    expecting = false;
                }
                'a'..='z' | 'A'..='Z' => {
                    require(expecting, "operator required")?;
                    while input
                        .next_if(|(_, v)| v.is_ascii_alphanumeric() || *v == '_')
                        .is_some()
                    {}
                    let end = input.peek().map_or(s.len(), |(i, _)| *i);
                    let name = &s[start..end];
                    require(name.len() <= 16, "constant name too long")?;
                    if !names.iter().any(|n| n == name) {
                        names.push(name.to_owned())
                    }
                    tokens.push(Token::Name(name.to_owned()));
                    expecting = false;
                }
                '(' => {
                    require(expecting, "operator required before parenthesis")?;
                    depth += 1;
                    ensure(
                        depth <= crate::takeoff::MAX_DEPTH,
                        "LIMIT",
                        "formula nesting too deep",
                    )?;
                    operators.push(c);
                }
                ')' => {
                    require(!expecting && depth > 0, "invalid closing parenthesis")?;
                    while let Some(op) = operators.pop() {
                        if op == '(' {
                            break;
                        }
                        tokens.push(Token::Operator(op));
                    }
                    depth -= 1;
                }
                _ => {
                    let op = match c {
                        '×' => '*',
                        '÷' => '/',
                        c => c,
                    };
                    require("+-*/".contains(op), "invalid formula character")?;
                    if expecting {
                        require("+-".contains(op), "operand required")?;
                        operators.push(if op == '-' { '~' } else { '#' });
                    } else {
                        while operators
                            .last()
                            .is_some_and(|o| *o != '(' && priority(*o) >= priority(op))
                        {
                            if let Some(o) = operators.pop() {
                                tokens.push(Token::Operator(o))
                            }
                        }
                        operators.push(op);
                        expecting = true;
                    }
                }
            }
        }
        require(!expecting && depth == 0, "incomplete formula")?;
        tokens.extend(operators.into_iter().rev().map(Token::Operator));
        Ok(Self { tokens, names })
    }
    pub fn evaluate(
        &self,
        constants: &HashMap<String, String>,
        digits: u32,
        half_up: bool,
    ) -> Result<String> {
        let mut stack = Vec::<Fraction>::new();
        let invalid = || Error::invalid("incomplete formula");
        for token in &self.tokens {
            match token {
                Token::Number(n) => stack.push(n.clone()),
                Token::Name(k) => stack.push(Fraction::decimal(
                    constants.get(k).ok_or(Error::invalid("unknown constant"))?,
                )?),
                Token::Operator('#') => {}
                Token::Operator('~') => {
                    let v = stack.last_mut().ok_or_else(invalid)?;
                    v.top = -v.top.clone();
                }
                Token::Operator(c) => {
                    let right = stack.pop().ok_or_else(invalid)?;
                    let left = stack.pop().ok_or_else(invalid)?;
                    stack.push(left.combine(right, *c)?);
                }
            }
        }
        stack.pop().ok_or_else(invalid)?.rounded(digits, half_up)
    }
}
