// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg(test)]
mod tests;

use crate::lex::{
    self,
    Delim::{Brace, Paren},
    DoubleUnit, Lexer, Token,
    TokenKind::{self},
};
use miette::Diagnostic;
use qsc_data_structures::{
    display::{
        write_field, write_list_field, writeln_field, writeln_header_with_span, writeln_list_field,
        writeln_opt_field,
    },
    span::Span,
};
use std::{fmt::Display, iter::Peekable, num::IntErrorKind, str::FromStr};
use thiserror::Error;

pub struct Circuit {
    pub span: Span,
    pub items: Vec<Item>,
}

impl Display for Circuit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln_header_with_span(f, "Circuit", self.span)?;
        write_list_field(f, "items", &self.items)
    }
}

pub enum Item {
    Instruction(Instruction),
    Block(Block),
}

impl Display for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Item::Instruction(instruction) => write!(f, "{instruction}"),
            Item::Block(block) => write!(f, "{block}"),
        }
    }
}

pub struct Block {
    pub span: Span,
    pub block_instruction: Instruction,
    pub items: Vec<Item>,
}

impl Display for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln_header_with_span(f, "Block", self.span)?;
        writeln_field(f, "block_instruction", &self.block_instruction)?;
        write_list_field(f, "items", &self.items)
    }
}

pub struct Instruction {
    pub span: Span,
    pub name: InstructionName,
    pub tag: Option<String>,
    pub args: Vec<Arg>,
    pub targets: Vec<Target>,
}

impl Display for Instruction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln_header_with_span(f, "Instruction", self.span)?;
        writeln_field(f, "name", &self.name)?;
        writeln_opt_field(f, "tag", self.tag.as_ref())?;
        writeln_list_field(f, "args", &self.args)?;
        write_list_field(f, "targets", &self.targets)
    }
}

pub struct InstructionName {
    pub value: String,
    pub span: Span,
}

impl Display for InstructionName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.value, self.span)
    }
}

#[derive(Clone, Copy)]
pub struct Arg {
    pub span: Span,
    pub value: ArgValue,
}

impl Display for Arg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Arg {}: {}", self.span, self.value)
    }
}

pub fn args_span(args: &[Arg]) -> Span {
    let (first, rest) = args.split_first().expect("argument list must not be empty");
    Span {
        lo: first.span.lo,
        hi: rest.last().unwrap_or(first).span.hi,
    }
}

pub fn targets_span(targets: &[Target]) -> Span {
    let (first, rest) = targets
        .split_first()
        .expect("target list must not be empty");
    Span {
        lo: first.span.lo,
        hi: rest.last().unwrap_or(first).span.hi,
    }
}

#[derive(Clone, Copy)]
pub enum ArgValue {
    Default(f64),
    Radians(f64),
}

impl Display for ArgValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArgValue::Default(value) => write!(f, "{value}"),
            ArgValue::Radians(value) => write!(f, "{value} rad"),
        }
    }
}

pub struct Target {
    pub span: Span,
    pub kind: TargetKind,
}

impl Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln_header_with_span(f, "Target", self.span)?;
        write_field(f, "kind", &self.kind)
    }
}

pub enum TargetKind {
    Qubit { negated: bool, value: u32 },
    MeasurementRecord { negated: bool, value: u32 },
    SweepBit { value: u32 },
    Pauli(PauliTarget),
    PauliProduct { factors: Vec<PauliTarget> },
    Loss { value: u32 },
}

impl Display for TargetKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TargetKind::Qubit { negated, value } => {
                if *negated {
                    write!(f, "Qubit(-{value})")
                } else {
                    write!(f, "Qubit({value})")
                }
            }
            TargetKind::MeasurementRecord { negated, value } => {
                if *negated {
                    write!(f, "MeasurementRecord(-{value})")
                } else {
                    write!(f, "MeasurementRecord({value})")
                }
            }
            TargetKind::SweepBit { value } => write!(f, "SweepBit({value})"),
            TargetKind::Pauli(target) => write!(f, "{target}"),
            TargetKind::Loss { value } => write!(f, "Loss({value})"),
            TargetKind::PauliProduct { factors } => {
                write!(f, "PauliProduct(")?;
                for (index, factor) in factors.iter().enumerate() {
                    if index > 0 {
                        write!(f, "*")?;
                    }
                    write!(f, "{factor}")?;
                }
                write!(f, ")")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pauli {
    X,
    Y,
    Z,
}

impl Pauli {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
        }
    }

    /// Multiplies two Paulis acting on the same qubit. Returns the resulting Pauli (`None` when
    /// they cancel to the identity) and the exponent `k` of the accompanying phase `i^k`.
    pub fn multiply(self, other: Pauli) -> (Option<Pauli>, u8) {
        use Pauli::{X, Y, Z};
        match (self, other) {
            (X, X) | (Y, Y) | (Z, Z) => (None, 0),
            (X, Y) => (Some(Z), 1),
            (Y, Z) => (Some(X), 1),
            (Z, X) => (Some(Y), 1),
            (Y, X) => (Some(Z), 3),
            (Z, Y) => (Some(X), 3),
            (X, Z) => (Some(Y), 3),
        }
    }
}

impl Display for Pauli {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Pauli {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "X" => Ok(Pauli::X),
            "Y" => Ok(Pauli::Y),
            "Z" => Ok(Pauli::Z),
            _ => Err(()),
        }
    }
}

#[derive(Clone, Copy)]
pub struct PauliTarget {
    pub span: Span,
    pub negated: bool,
    pub pauli: Pauli,
    pub qubit: u32,
}

impl Display for PauliTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Pauli({}{} {})",
            if self.negated { "-" } else { "" },
            self.pauli,
            self.qubit
        )
    }
}

#[derive(Clone, Debug, Diagnostic, Error)]
pub enum Error {
    #[error(transparent)]
    #[diagnostic(transparent)]
    Lex(lex::Error),
    #[error("expected {expected}, found {found}")]
    #[diagnostic(code("Qdk.Stim.Parser.ExpectedToken"))]
    ExpectedToken {
        expected: TokenKind,
        found: TokenKind,
        #[label]
        span: Span,
    },
    #[error("expected {expected}, found {found}")]
    #[diagnostic(code("Qdk.Stim.Parser.Expected"))]
    Expected {
        expected: &'static str,
        found: TokenKind,
        #[label]
        span: Span,
    },
    #[error("unexpected end of input")]
    #[diagnostic(code("Qdk.Stim.Parser.UnexpectedEof"))]
    UnexpectedEof {
        #[label]
        span: Span,
    },
    #[error("integer literal is too large to fit in a 32-bit unsigned integer")]
    #[diagnostic(code("Qdk.Stim.Parser.IntegerTooLarge"))]
    IntegerTooLarge {
        #[label]
        span: Span,
    },
    #[error("floating-point literal is too large to fit in a 64-bit float")]
    #[diagnostic(code("Qdk.Stim.Parser.FloatTooLarge"))]
    FloatTooLarge {
        #[label]
        span: Span,
    },
    #[error("measurement record offset cannot be zero; the most recent measurement is rec[-1]")]
    #[diagnostic(code("Qdk.Stim.Parser.ZeroMeasurementRecord"))]
    ZeroMeasurementRecord {
        #[label]
        span: Span,
    },
    #[error("only qubit and Pauli targets can be negated with '!'")]
    #[diagnostic(code("Qdk.Stim.Parser.CannotNegateTarget"))]
    CannotNegateTarget {
        #[label]
        span: Span,
    },
    #[error("input is too large; Stim programs must be smaller than 4 GiB")]
    #[diagnostic(code("Qdk.Stim.Parser.InputTooLarge"))]
    InputTooLarge,
}

struct Parser<'a> {
    input: &'a str,
    input_len: u32,
    tokens: Peekable<Lexer<'a>>,
    errors: Vec<Error>,
}

impl<'a> Parser<'a> {
    pub fn new(input: &'a str) -> Self {
        let mut errors = Vec::new();
        let input_len = u32::try_from(input.len()).unwrap_or_else(|_| {
            errors.push(Error::InputTooLarge);
            u32::MAX
        });
        Self {
            input,
            input_len,
            tokens: Lexer::new(input).peekable(),
            errors,
        }
    }

    fn next(&mut self) -> Option<Token> {
        loop {
            match self.tokens.next()? {
                Ok(token) => return Some(token),
                Err(error) => self.emit_error(Error::Lex(error)),
            }
        }
    }

    fn peek(&mut self) -> Option<Token> {
        loop {
            match *self.tokens.peek()? {
                Ok(token) => return Some(token),
                Err(error) => {
                    self.emit_error(Error::Lex(error));
                    self.tokens.next();
                }
            }
        }
    }

    fn next_if(&mut self, func: impl FnOnce(Token) -> bool) -> Option<Token> {
        if self.peek().is_some_and(func) {
            self.next()
        } else {
            None
        }
    }

    fn slice_input(&self, span: Span) -> &str {
        self.input
            .get(span.lo as usize..span.hi as usize)
            .unwrap_or("")
    }

    fn emit_error(&mut self, error: Error) {
        self.errors.push(error);
    }

    fn emit_eof_error(&mut self) {
        self.emit_error(Error::UnexpectedEof {
            span: Span {
                lo: self.input_len,
                hi: self.input_len,
            },
        });
    }

    fn expect_any(&mut self) -> Option<Token> {
        let token = self.next();
        if token.is_none() {
            self.emit_eof_error();
        }
        token
    }

    fn expect_token(&mut self, expected_kind: TokenKind) -> Option<Token> {
        match self.next() {
            Some(token) if token.kind == expected_kind => Some(token),
            Some(token) => {
                self.emit_error(Error::ExpectedToken {
                    expected: expected_kind,
                    found: token.kind,
                    span: token.span,
                });
                None
            }
            None => {
                self.emit_eof_error();
                None
            }
        }
    }

    fn expect_line_end(&mut self) -> Option<()> {
        match self.peek() {
            None => Some(()), // End of file
            Some(t) if t.kind == TokenKind::Newline => {
                self.next();
                Some(())
            }
            Some(t) => {
                self.emit_error(Error::ExpectedToken {
                    expected: TokenKind::Newline,
                    found: t.kind,
                    span: t.span,
                });
                None
            }
        }
    }

    pub fn parse_circuit(&mut self) -> Circuit {
        let mut items = Vec::new();

        while self.peek().is_some() {
            match self.parse_item() {
                Some(item) => items.push(item),
                None => self.recover_to_line_end(),
            }
        }

        Circuit {
            span: Span {
                lo: 0,
                hi: self.input_len,
            },
            items,
        }
    }

    fn recover_to_line_end(&mut self) {
        while let Some(token) = self.next() {
            if token.kind == TokenKind::Newline {
                break;
            }
        }
    }

    fn parse_item(&mut self) -> Option<Item> {
        // Skip any leading newlines
        while self.peek().is_some_and(|t| t.kind == TokenKind::Newline) {
            self.next();
        }

        let first_token = self.peek()?;
        if let TokenKind::InstructionName = first_token.kind {
            // Could be the start of a block or of a line
            let instruction = self.parse_instruction()?;
            if let Some(token) = self.peek()
                && token.kind == TokenKind::Open(Brace)
            {
                return Some(Item::Block(self.parse_block(instruction)?));
            }

            self.expect_line_end()?;
            Some(Item::Instruction(instruction))
        } else {
            self.emit_error(Error::ExpectedToken {
                expected: TokenKind::InstructionName,
                found: first_token.kind,
                span: first_token.span,
            });
            None
        }
    }

    fn parse_block(&mut self, instruction: Instruction) -> Option<Block> {
        let lo = instruction.span.lo;
        let mut items = Vec::new();
        self.expect_token(TokenKind::Open(Brace))?;
        self.expect_token(TokenKind::Newline)?;
        while self
            .peek()
            .is_some_and(|t| t.kind != TokenKind::Close(Brace))
        {
            match self.parse_item() {
                Some(item) => items.push(item),
                None => self.recover_to_line_end(),
            }
        }
        let closing_brace = self.expect_token(TokenKind::Close(Brace))?;
        self.expect_line_end()?;
        let hi = closing_brace.span.hi;
        Some(Block {
            span: Span { lo, hi },
            block_instruction: instruction,
            items,
        })
    }

    fn parse_instruction(&mut self) -> Option<Instruction> {
        let name_token = self.expect_token(TokenKind::InstructionName)?;
        let lo = name_token.span.lo;
        let name = self.extract_string(name_token.span);

        let tag_token = self.next_if(|t| t.kind == TokenKind::Tag);
        let tag: Option<String> = tag_token.map(|tag_token| {
            self.extract_string(Span {
                lo: tag_token.span.lo + 1,
                hi: tag_token.span.hi - 1,
            })
        });

        let mut args = Vec::new();
        let mut targets = Vec::new();
        let mut paren_hi = None;

        if self
            .peek()
            .is_some_and(|t| t.kind == TokenKind::Open(Paren))
        {
            self.expect_token(TokenKind::Open(Paren))?; // consume '('
            // Parse first arg (no leading comma)
            if self
                .peek()
                .is_some_and(|t| t.kind != TokenKind::Close(Paren))
            {
                args.push(self.parse_arg()?);
            }
            // Each subsequent arg must be preceded by a comma
            while self
                .peek()
                .is_some_and(|t| t.kind != TokenKind::Close(Paren))
            {
                self.expect_token(TokenKind::Comma)?;
                args.push(self.parse_arg()?);
            }
            paren_hi = Some(self.expect_token(TokenKind::Close(Paren))?.span.hi);
        }

        while self
            .peek()
            .is_some_and(|token| !matches!(token.kind, TokenKind::Newline | TokenKind::Open(Brace)))
        {
            targets.push(self.parse_target()?);
        }

        // The span ends at the rightmost component present: targets, else args,
        // else tag, else just the name.
        let hi = targets
            .last()
            .map(|t| t.span.hi)
            .or(paren_hi)
            .or(tag_token.map(|t| t.span.hi))
            .unwrap_or(name_token.span.hi);

        Some(Instruction {
            span: Span { lo, hi },
            name: InstructionName {
                value: name,
                span: name_token.span,
            },
            tag,
            args,
            targets,
        })
    }

    fn parse_arg(&mut self) -> Option<Arg> {
        let token = self.expect_any()?;

        let value = match token.kind {
            TokenKind::Uint | TokenKind::Double(DoubleUnit::Default) => {
                ArgValue::Default(self.extract_double(token.span)?)
            }
            TokenKind::Double(DoubleUnit::Radians) => {
                let value_span = Span {
                    lo: token.span.lo,
                    hi: token.span.hi - 3, // strip "rad" suffix
                };
                ArgValue::Radians(self.extract_double(value_span)?)
            }
            found => {
                self.emit_error(Error::Expected {
                    expected: "number",
                    found,
                    span: token.span,
                });
                return None;
            }
        };

        Some(Arg {
            span: token.span,
            value,
        })
    }

    fn parse_target(&mut self) -> Option<Target> {
        let bang = self.next_if(|t| t.kind == TokenKind::Bang);
        let negated = bang.is_some();

        let first_token = self.expect_any()?;
        let mut span = Self::negatable_target_span(bang, first_token);

        let kind = match first_token.kind {
            TokenKind::Uint => TargetKind::Qubit {
                negated,
                value: self.extract_uint(first_token)?,
            },
            TokenKind::Pauli => {
                let first = self.parse_pauli_target(bang, first_token)?;
                if self.peek().is_some_and(|t| t.kind == TokenKind::Star) {
                    self.parse_pauli_product(first, &mut span)?
                } else {
                    TargetKind::Pauli(first)
                }
            }
            TokenKind::Loss => TargetKind::Loss {
                value: self.extract_prefix_and_suffix(first_token)?.1,
            },
            TokenKind::Rec => {
                // Strips 'rec[-' prefix and trailing ']'.
                let value_span = Span {
                    lo: first_token.span.lo + 5,
                    hi: first_token.span.hi - 1,
                };
                let value = self.extract_uint_from_span(first_token, value_span)?;
                if value == 0 {
                    self.emit_error(Error::ZeroMeasurementRecord { span: value_span });
                    return None;
                }
                TargetKind::MeasurementRecord { negated, value }
            }
            TokenKind::Sweep => TargetKind::SweepBit {
                // Strips 'sweep[' prefix and trailing ']'.
                value: self.extract_uint_from_span(
                    first_token,
                    Span {
                        lo: first_token.span.lo + 6,
                        hi: first_token.span.hi - 1,
                    },
                )?,
            },
            TokenKind::Star if negated => {
                self.emit_error(Error::CannotNegateTarget {
                    span: first_token.span,
                });
                return None;
            }
            _ => {
                self.emit_error(Error::Expected {
                    expected: "a valid target",
                    found: first_token.kind,
                    span: first_token.span,
                });
                return None;
            }
        };

        if let Some(bang) = bang
            && !matches!(
                &kind,
                TargetKind::Qubit { .. }
                    | TargetKind::Pauli { .. }
                    | TargetKind::MeasurementRecord { .. }
                    | TargetKind::PauliProduct { .. }
            )
        {
            self.emit_error(Error::CannotNegateTarget { span: bang.span });
            return None;
        }

        Some(Target { span, kind })
    }

    /// Parses the factors after `first` in a product like `X0*!Y1*Z2`, extending `span` to the
    /// last factor.
    fn parse_pauli_product(&mut self, first: PauliTarget, span: &mut Span) -> Option<TargetKind> {
        let mut factors = vec![first];
        while self.next_if(|t| t.kind == TokenKind::Star).is_some() {
            let bang = self.next_if(|t| t.kind == TokenKind::Bang);
            let token = self.expect_token(TokenKind::Pauli)?;
            let factor = self.parse_pauli_target(bang, token)?;
            span.hi = factor.span.hi;
            factors.push(factor);
        }

        Some(TargetKind::PauliProduct { factors })
    }

    fn parse_pauli_target(&mut self, bang: Option<Token>, token: Token) -> Option<PauliTarget> {
        let (pauli, qubit) = self.extract_pauli_and_qubit(token)?;
        Some(PauliTarget {
            span: Self::negatable_target_span(bang, token),
            negated: bang.is_some(),
            pauli,
            qubit,
        })
    }

    fn negatable_target_span(bang: Option<Token>, token: Token) -> Span {
        Span {
            lo: bang.unwrap_or(token).span.lo,
            hi: token.span.hi,
        }
    }

    fn extract_pauli_and_qubit(&mut self, token: Token) -> Option<(Pauli, u32)> {
        let (prefix, value) = self.extract_prefix_and_suffix(token)?;
        let Ok(pauli) = prefix.parse::<Pauli>() else {
            unreachable!("lexer guarantees a valid Pauli");
        };

        Some((pauli, value))
    }

    fn extract_prefix_and_suffix(&mut self, token: Token) -> Option<(&str, u32)> {
        let suffix = self.extract_uint_from_span(
            token,
            Span {
                lo: token.span.lo + 1,
                hi: token.span.hi,
            },
        )?;
        let prefix = self.slice_input(Span {
            lo: token.span.lo,
            hi: token.span.lo + 1,
        });
        Some((prefix, suffix))
    }

    fn extract_uint(&mut self, token: Token) -> Option<u32> {
        self.extract_uint_from_span(token, token.span)
    }

    fn extract_uint_from_span(&mut self, token: Token, span: Span) -> Option<u32> {
        match self.slice_input(span).parse::<u32>() {
            Ok(value) => Some(value),
            Err(error) => {
                self.emit_error(match error.kind() {
                    IntErrorKind::PosOverflow => Error::IntegerTooLarge { span },
                    _ => Error::Expected {
                        expected: "an integer",
                        found: token.kind,
                        span,
                    },
                });
                None
            }
        }
    }

    fn extract_double(&mut self, value_span: Span) -> Option<f64> {
        let value = self
            .slice_input(value_span)
            .parse::<f64>()
            .unwrap_or_else(|_| unreachable!("lexer guarantees a valid double literal"));

        if !value.is_finite() {
            self.emit_error(Error::FloatTooLarge { span: value_span });
            return None;
        }
        Some(value)
    }

    fn extract_string(&self, source_span: Span) -> String {
        self.slice_input(source_span).to_string()
    }
}

pub fn parse(input: &str) -> (Circuit, Vec<Error>) {
    let mut parser = Parser::new(input);
    let circuit = parser.parse_circuit();
    (circuit, parser.errors)
}
