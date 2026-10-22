//! Terminal input and output transport, including non-interactive stdin.
use super::{output, result::Execution};
use nekos::Result;
use rustyline::{DefaultEditor, error::ReadlineError};
use std::io::{self, IsTerminal, Write};

pub(super) struct Terminal {
    interactive_editor: Option<DefaultEditor>,
}
impl Terminal {
    pub fn new() -> Result<Self> {
        Ok(Self {
            interactive_editor: io::stdin()
                .is_terminal()
                .then(DefaultEditor::new)
                .transpose()?,
        })
    }
    pub fn banner(current_session_id: Option<&str>) -> Result<()> {
        output::banner(&mut io::stdout().lock(), current_session_id)
    }
    pub fn render_parse_feedback(feedback: &clap::Error) -> Result<()> {
        output::render_parse_feedback(feedback, &mut io::stdout().lock(), &mut io::stderr().lock())
    }
    pub fn render(execution: &Execution) -> Result<()> {
        output::render(
            execution,
            &mut io::stdout().lock(),
            &mut io::stderr().lock(),
        )
    }
    pub fn read_line(&mut self, current_session_id: Option<&str>) -> Result<Option<String>> {
        let prompt = format!(
            "{}> ",
            current_session_id.map_or("no-session", output::short_id)
        );
        if let Some(interactive_editor) = &mut self.interactive_editor {
            return match interactive_editor.readline(&prompt) {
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
    pub fn record_input(&mut self, input: &str) -> Result<()> {
        if let Some(interactive_editor) = &mut self.interactive_editor {
            interactive_editor.add_history_entry(input)?;
        }
        Ok(())
    }
}
