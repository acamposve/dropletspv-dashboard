use time::OffsetDateTime;

/// Port for reading the current UTC instant.
///
/// Implementations are provided by the composition root; tests can use a fixed clock.
pub trait Clock: Send + Sync {
    /// Returns the current instant in UTC.
    fn now(&self) -> OffsetDateTime;
}
