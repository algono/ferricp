//! Interactive `[y/N]` confirmation.

use std::io::{self, BufRead, Write};

/// Where confirmations are asked and answered; diagnostics belong in `err` too.
pub struct Prompt<R, W> {
    /// Whether `reader` is a terminal; callers must not ask for confirmation otherwise.
    pub is_tty: bool,
    pub reader: R,
    pub err: W,
}

impl<R: BufRead, W: Write> Prompt<R, W> {
    /// Asks a `[y/N]` question; only `y` or `yes` accepts, so an empty answer or EOF declines.
    pub fn confirm(&mut self, question: &str) -> io::Result<bool> {
        write!(self.err, "{question} [y/N] ")?;
        self.err.flush()?;
        let mut answer = String::new();
        if self.reader.read_line(&mut answer)? == 0 {
            writeln!(self.err)?;
        }
        let answer = answer.trim();
        Ok(answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_yes_accepts() {
        for (input, expected) in [
            ("y\n", true),
            ("Y\r\n", true),
            ("yes\n", true),
            (" YeS \n", true),
            ("y", true),
            ("n\n", false),
            ("no\n", false),
            ("yess\n", false),
            ("\n", false),
            ("", false),
        ] {
            let mut prompt = Prompt {
                is_tty: true,
                reader: input.as_bytes(),
                err: Vec::new(),
            };
            assert_eq!(prompt.confirm("Sure?").unwrap(), expected, "{input:?}");
            assert!(prompt.err.starts_with(b"Sure? [y/N] "));
        }
    }
}
