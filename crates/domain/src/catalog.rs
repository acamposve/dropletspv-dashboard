use time::OffsetDateTime;

/// Catalog families cached from DigitalOcean metadata endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CatalogKind {
    Sizes,
    Regions,
    Images,
    SshKeys,
}

impl CatalogKind {
    /// Stable textual representation used by persistence adapters.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sizes => "sizes",
            Self::Regions => "regions",
            Self::Images => "images",
            Self::SshKeys => "ssh_keys",
        }
    }

    /// Parses the stable textual representation.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "sizes" => Some(Self::Sizes),
            "regions" => Some(Self::Regions),
            "images" => Some(Self::Images),
            "ssh_keys" => Some(Self::SshKeys),
            _ => None,
        }
    }
}

/// Validated metadata payload cached for a catalog family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedCatalog {
    pub kind: CatalogKind,
    pub payload_json: String,
    pub fetched_at: OffsetDateTime,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_kind_roundtrips_through_strings() {
        for kind in [
            CatalogKind::Sizes,
            CatalogKind::Regions,
            CatalogKind::Images,
            CatalogKind::SshKeys,
        ] {
            assert_eq!(CatalogKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(CatalogKind::parse("unknown"), None);
    }
}
