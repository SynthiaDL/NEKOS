//! Terminal input and output transport, including non-interactive stdin.
use super::{output, result::Execution};
use nekos::Result;
use rustyline::{DefaultEditor, error::ReadlineError};
use std::io::{self, IsTerminal, Write};

pub(super) struct Terminal {
    editor: Option<DefaultEditor>,
}
impl Terminal {
    pub fn new() -> Result<Self> {
        Ok(Self {
            editor: io::stdin()
                .is_terminal()
                .then(DefaultEditor::new)
                .transpose()?,
        })
    }
    pub fn banner(current: Option<&str>) -> Result<()> {
        output::banner(&mut io::stdout().lock(), current)
    }
    pub fn render(execution: &Execution) -> Result<()> {
        output::render(
            execution,
            &mut io::stdout().lock(),
            &mut io::stderr().lock(),
        )
    }
    pub fn read_line(&mut self, current: Option<&str>) -> Result<Option<String>> {
        let prompt = format!("{}> ", current.map_or("no-session", output::short_id));
        if let Some(editor) = &mut self.editor {
            return match editor.readline(&prompt) {
                Ok(line) => Ok(Some(line)),
                Err(ReadlineError::Interrupted) => Ok(Some(String::new())),
                Err(ReadlineError::Eof) => Ok(None),
                Err(error) => Err(error.into()),
            };
        }
        let mut out = io::stdout().lock();
        write!(out, "{prompt}")?;
        out.flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            Ok(None)
        } else {
            Ok(Some(line))
        }
    }
    pub fn remember(&mut self, input: &str) -> Result<()> {
        if let Some(editor) = &mut self.editor {
            editor.add_history_entry(input)?;
        }
        Ok(())
    }
}
