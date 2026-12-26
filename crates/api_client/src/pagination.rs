use serde::de::DeserializeOwned;

/// A paginated DigitalOcean response that can expose its items and next-page flag.
pub(crate) trait PageResponse: DeserializeOwned {
    type Item;

    fn into_items(self) -> (Vec<Self::Item>, bool);
}
