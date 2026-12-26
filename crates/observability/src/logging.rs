use std::error::Error;

use tracing_subscriber::EnvFilter;

use crate::RedactingWriter;

/// Initializes structured JSON logging to stderr with central redaction.
pub fn init_logging() -> Result<(), Box<dyn Error + Send + Sync>> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    tracing_subscriber::fmt()
        .json()
        .with_ansi(false)
        .with_env_filter(filter)
        .with_writer(|| RedactingWriter::new(std::io::stderr()))
        .try_init()?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};

    use tracing_subscriber::fmt::MakeWriter;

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

    #[derive(Clone)]
    struct SharedMakeWriter(SharedBuffer);

    impl<'a> MakeWriter<'a> for SharedMakeWriter {
        type Writer = RedactingWriter<SharedBuffer>;

        fn make_writer(&'a self) -> Self::Writer {
            RedactingWriter::new(self.0.clone())
        }
    }

    #[test]
    fn structured_logs_never_contain_tokens_or_authorization_values() {
        let output = SharedBuffer::default();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_ansi(false)
            .with_writer(SharedMakeWriter(output.clone()))
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(
                operation = "list_droplets",
                token = "dop_v1_fake_log_token",
                "Authorization: Bearer dop_v1_fake_log_token"
            );
        });

        let captured = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        assert!(!captured.contains("dop_v1_fake_log_token"), "{captured}");
        assert!(!captured.contains("authorization"), "{captured}");
        assert!(!captured.contains("Bearer"), "{captured}");
        assert!(captured.contains("list_droplets"), "{captured}");
    }
}
