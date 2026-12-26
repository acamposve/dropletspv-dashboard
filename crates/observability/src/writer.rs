use std::io::{self, Write};

use crate::redact;

/// Writer that buffers complete lines and redacts them before forwarding.
///
/// Buffering prevents credentials split across writes from escaping redaction.
pub struct RedactingWriter<W: Write> {
    inner: W,
    buffer: Vec<u8>,
}

impl<W: Write> RedactingWriter<W> {
    /// Wraps an output writer.
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            buffer: Vec::new(),
        }
    }

    fn flush_complete_lines(&mut self) -> io::Result<()> {
        let Some(last_newline) = self.buffer.iter().rposition(|byte| *byte == b'\n') else {
            return Ok(());
        };

        let complete = self.buffer.drain(..=last_newline).collect::<Vec<_>>();
        let text = String::from_utf8_lossy(&complete);
        let redacted = redact(&text);
        self.inner.write_all(redacted.as_bytes())
    }

    fn flush_remainder(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }

        let text = String::from_utf8_lossy(&self.buffer);
        let redacted = redact(&text);
        self.buffer.clear();
        self.inner.write_all(redacted.as_bytes())
    }
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(buf);
        self.flush_complete_lines()?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_remainder()?;
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Clone, Default)]
    struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedBuffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .expect("test buffer mutex")
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn buffers_split_writes_until_a_complete_line() {
        let output = SharedBuffer::default();
        let mut writer = RedactingWriter::new(output.clone());
        let token = "dop_v1_fake_split_token";

        writer
            .write_all(b"Authorization: Bearer dop_v1_fake_")
            .unwrap();
        writer.write_all(b"split_token\nnext line\n").unwrap();
        writer.flush().unwrap();

        let captured = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        assert!(!captured.contains(token), "{captured}");
        assert!(!captured.contains("Authorization"), "{captured}");
        assert!(!captured.contains("Bearer"), "{captured}");
        assert!(captured.contains("next line"));
    }

    #[test]
    fn flush_processes_a_trailing_line_without_newline() {
        let output = SharedBuffer::default();
        let mut writer = RedactingWriter::new(output.clone());

        writer.write_all(b"token=not-a-real-token").unwrap();
        writer.flush().unwrap();

        let captured = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        assert!(!captured.contains("not-a-real-token"), "{captured}");
        assert!(!captured.contains("token="), "{captured}");
    }
}
