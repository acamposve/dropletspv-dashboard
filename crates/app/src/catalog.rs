use dropletspv_domain::{
    CreateDropletQuote, CreateDropletRequest, DropletName, DropletSummary, Image, ImageRef, Region,
    RegionSlug, Size, SizeSlug, SshKey, SshKeyRef,
};
use time::{Duration, OffsetDateTime};

use crate::error::{ErrorCategory, UserFacingError};
use crate::view_model::{CatalogViewModel, CreateDropletDraft};

/// In-memory catalog state loaded from the cache or refreshed from the API.
#[derive(Debug, Default)]
pub struct CatalogState {
    pub sizes: Vec<Size>,
    pub regions: Vec<Region>,
    pub images: Vec<Image>,
    pub ssh_keys: Vec<SshKey>,
    pub sizes_fetched_at: Option<OffsetDateTime>,
    pub regions_fetched_at: Option<OffsetDateTime>,
    pub images_fetched_at: Option<OffsetDateTime>,
    pub ssh_keys_fetched_at: Option<OffsetDateTime>,
    pub error: Option<UserFacingError>,
}

impl CatalogState {
    /// Whether any catalog family is missing or older than the allowed window.
    pub fn is_stale(&self, now: OffsetDateTime, interval: Duration) -> bool {
        let timestamps = [
            self.sizes_fetched_at,
            self.regions_fetched_at,
            self.images_fetched_at,
            self.ssh_keys_fetched_at,
        ];
        timestamps
            .iter()
            .any(|timestamp| timestamp.is_none_or(|fetched_at| now - fetched_at > interval))
    }

    /// Oldest fetch timestamp across the four catalog families.
    pub fn oldest_fetched_at(&self) -> Option<OffsetDateTime> {
        let timestamps = [
            self.sizes_fetched_at?,
            self.regions_fetched_at?,
            self.images_fetched_at?,
            self.ssh_keys_fetched_at?,
        ];
        timestamps.into_iter().min()
    }

    /// View used by the creation form.
    pub fn view(&self, now: OffsetDateTime, interval: Duration) -> CatalogViewModel {
        CatalogViewModel {
            sizes: self.sizes.clone(),
            regions: self.regions.clone(),
            images: self.images.clone(),
            ssh_keys: self.ssh_keys.clone(),
            fetched_at: self.oldest_fetched_at(),
            stale: self.is_stale(now, interval) || self.error.is_some(),
            error: self.error.clone(),
        }
    }
}

/// Validates a raw creation draft against the catalogs and current Droplets.
///
/// Returns the validated quote and whether the name already exists (a warning,
/// not a rejection). The caller must ensure the catalogs are fresh before
/// calling this function.
pub fn build_quote(
    draft: &CreateDropletDraft,
    catalogs: &CatalogState,
    droplets: &[DropletSummary],
) -> Result<(CreateDropletQuote, bool), UserFacingError> {
    let name = DropletName::new(draft.name.clone()).map_err(domain_error)?;
    let region_slug = RegionSlug::new(draft.region.clone()).map_err(domain_error)?;
    let size_slug = SizeSlug::new(draft.size_slug.clone()).map_err(domain_error)?;
    let image_ref = parse_image_ref(&draft.image_ref)?;

    let ssh_keys = draft
        .ssh_key_ids
        .iter()
        .map(|id| SshKeyRef::from_id(*id).map_err(domain_error))
        .collect::<Result<Vec<_>, _>>()?;

    let request = CreateDropletRequest {
        name: name.clone(),
        region: region_slug.clone(),
        size: size_slug.clone(),
        image: image_ref.clone(),
        ssh_keys,
        backups: draft.backups,
        ipv6: draft.ipv6,
        monitoring: draft.monitoring,
        tags: draft.tags.clone(),
    };
    request.validate().map_err(domain_error)?;

    let region = catalogs
        .regions
        .iter()
        .find(|region| region.slug == region_slug.as_str())
        .ok_or_else(|| validation("La región seleccionada no existe en el catálogo."))?;
    if !region.available {
        return Err(validation(
            "La región seleccionada no está disponible en DigitalOcean.",
        ));
    }

    let size = catalogs
        .sizes
        .iter()
        .find(|size| size.slug == size_slug.as_str())
        .ok_or_else(|| validation("El tamaño seleccionado no existe en el catálogo."))?;
    if !size.available {
        return Err(validation(
            "El tamaño seleccionado no está disponible en DigitalOcean.",
        ));
    }
    if !size
        .regions
        .iter()
        .any(|region| region == region_slug.as_str())
        || !region.sizes.iter().any(|size| size == size_slug.as_str())
    {
        return Err(validation(
            "El tamaño seleccionado no está disponible en la región elegida.",
        ));
    }

    let image = catalogs
        .images
        .iter()
        .find(|image| image_matches(image, &image_ref))
        .ok_or_else(|| validation("La imagen seleccionada no existe en el catálogo."))?;
    if !image.available {
        return Err(validation("La imagen seleccionada no está disponible."));
    }
    if image.distribution.is_none() {
        return Err(validation(
            "La imagen seleccionada no es una imagen de distribución permitida.",
        ));
    }
    if !image
        .regions
        .iter()
        .any(|region| region == region_slug.as_str())
    {
        return Err(validation(
            "La imagen seleccionada no está disponible en la región elegida.",
        ));
    }

    for key_ref in &request.ssh_keys {
        let found = match key_ref {
            SshKeyRef::Id(id) => catalogs.ssh_keys.iter().any(|key| key.id == *id),
            SshKeyRef::Fingerprint(fingerprint) => catalogs
                .ssh_keys
                .iter()
                .any(|key| key.fingerprint == *fingerprint),
        };
        if !found {
            return Err(validation(
                "Una de las SSH keys seleccionadas no pertenece a la cuenta.",
            ));
        }
    }

    let catalog_fetched_at = catalogs
        .oldest_fetched_at()
        .ok_or_else(|| validation("Los catálogos no tienen una fecha de carga válida."))?;
    let quote = CreateDropletQuote::new(request, size.price_monthly_usd, catalog_fetched_at)
        .map_err(domain_error)?;
    let duplicate = droplets
        .iter()
        .any(|droplet| droplet.name.eq_ignore_ascii_case(name.as_str()));

    Ok((quote, duplicate))
}

fn parse_image_ref(value: &str) -> Result<ImageRef, UserFacingError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(validation("La imagen seleccionada es obligatoria."));
    }

    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        let id = value
            .parse::<u64>()
            .map_err(|_| validation("El ID de la imagen no es válido."))?;
        ImageRef::from_id(id).map_err(domain_error)
    } else {
        ImageRef::from_slug(value.to_owned()).map_err(domain_error)
    }
}

fn image_matches(image: &Image, reference: &ImageRef) -> bool {
    match reference {
        ImageRef::Id(id) => image.id == *id,
        ImageRef::Slug(slug) => image.slug.as_deref() == Some(slug.as_str()),
    }
}

fn domain_error(error: dropletspv_domain::DomainError) -> UserFacingError {
    UserFacingError::from_domain(&error)
}

fn validation(message: &str) -> UserFacingError {
    UserFacingError::new(ErrorCategory::Validation, message)
}
