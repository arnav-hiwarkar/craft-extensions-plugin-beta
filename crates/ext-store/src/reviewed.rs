use crate::{
    state::Origin,
    store::{Result, digest, error},
    unpack::{Caps, check},
};
use craft_ext_core::{manifest::Manifest, tier::Tier};

#[derive(Clone, Debug, PartialEq)]
pub struct Reviewed {
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub manifest: Manifest,
    pub tier: Tier,
    pub origin: Origin,
}

impl Reviewed {
    pub fn new(bytes: Vec<u8>, tier: Tier, origin: Origin) -> Result<Self> {
        let manifest = check(&bytes, Caps::default()).map_err(error)?;
        let sha256 = digest(&bytes);
        admit(&manifest, tier, &origin, &sha256)?;
        Ok(Self { bytes, sha256, manifest, tier, origin })
    }

    pub fn check_sha256(&self, approved: &str) -> Result<()> {
        let approved = approved.trim().to_ascii_lowercase();
        if approved.len() != 64 || !approved.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(error("the approved SHA-256 is not 64 hex digits"));
        }
        let actual = digest(&self.bytes);
        if actual != approved || actual != self.sha256 {
            return Err(error(format!("the package has SHA-256 {actual}, not the approved {approved}: review it again")));
        }
        Ok(())
    }
}

pub(crate) fn admit(manifest: &Manifest, tier: Tier, origin: &Origin, sha256: &str) -> Result<()> {
    craft_ext_core::tier::check_id(tier, &manifest.id).map_err(error)?;
    crate::source::admit(manifest, origin)?;
    if let Origin::Local { sha256: local } = origin
        && local != sha256
    {
        return Err(error("local origin digest does not match"));
    }
    Ok(())
}
