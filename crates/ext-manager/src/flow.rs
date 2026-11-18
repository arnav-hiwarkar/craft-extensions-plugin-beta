use crate::{Word, worker::SetupChoice};
use craft_ext_core::{
    contract::Provided,
    id::{AppId, ExtensionId},
    manifest::{Manifest, NativeMode},
    permission::{Permission, warnings},
    risk::Risk,
    tier::Tier,
    version::Version,
};
use craft_ext_store::{manager::Approval, state::AppSetup};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowKind {
    Install,
    Update,
    Rollback,
    InstallMissing,
}

impl FlowKind {
    pub fn done(self) -> Word {
        match self {
            FlowKind::Install | FlowKind::InstallMissing => Word::NoticeInstalled,
            FlowKind::Update => Word::NoticeUpdated,
            FlowKind::Rollback => Word::NoticeRolledBack,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeWarning {
    FullAccess,
    Restricted,
}

impl NativeWarning {
    pub fn of(m: &Manifest) -> Option<Self> {
        m.native_mode().map(Self::from_mode)
    }

    pub fn from_mode(mode: NativeMode) -> Self {
        match mode {
            NativeMode::Full => NativeWarning::FullAccess,
            NativeMode::Restricted => NativeWarning::Restricted,
        }
    }

    pub fn word(self) -> Word {
        match self {
            NativeWarning::FullAccess => Word::WarningNativeFull,
            NativeWarning::Restricted => Word::WarningNativeRestricted,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Working(Word),
    Setup(Box<Setup>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    pub app: AppId,
    pub kind: FlowKind,
    pub step: Step,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupContribution {
    pub id: String,
    pub label: String,
    pub on: bool,
    pub unavailable: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupPermission {
    pub permission: Permission,
    pub sentence: String,
    pub why: Option<String>,
    pub required: bool,
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub id: ExtensionId,
    pub app: AppId,
    pub version: Version,
    pub name: String,
    pub tier: Tier,
    pub sha256: String,
    pub risk: Risk,
    pub disclaimer: Option<&'static str>,
    pub contributions: Vec<SetupContribution>,
    pub permissions: Vec<SetupPermission>,
    pub warnings: Vec<String>,
    pub native: Option<NativeWarning>,
    pub full_access: bool,
    pub platform_ok: bool,
    pub compatible: bool,
    pub dependencies: Vec<(ExtensionId, Version)>,
    unticked: BTreeSet<Permission>,
    manifest: Manifest,
}

impl Setup {
    pub(crate) fn new(
        manifest: Manifest,
        (tier, sha256): (Tier, String),
        app: AppId,
        saved: Option<&AppSetup>,
        provided: &Provided,
        platform: &str,
        dependencies: Vec<(ExtensionId, Version)>,
    ) -> Self {
        let contributions = manifest
            .contributions_for(&app)
            .map(|c| {
                let unavailable = provided
                    .unsupported
                    .iter()
                    .find(|(kind, _)| *kind == c.kind)
                    .map(|(_, reason)| reason.clone())
                    .or_else(|| c.contract.check(provided).map(|r| r.to_string()));
                let on = unavailable.is_none() && saved.is_none_or(|s| s.enabled.contains(&c.id));
                SetupContribution { id: c.id.clone(), label: c.label.clone(), on, unavailable }
            })
            .collect();
        let (risk, disclaimer) = craft_ext_store::manager::terms(&manifest, tier);
        let mut setup = Setup {
            id: manifest.id.clone(),
            version: manifest.version,
            name: manifest.name.clone(),
            tier,
            sha256,
            risk,
            disclaimer,
            contributions,
            permissions: vec![],
            warnings: vec![],
            native: NativeWarning::of(&manifest),
            full_access: manifest.is_native(),
            platform_ok: manifest.native.as_ref().is_none_or(|n| n.executables.contains_key(platform)),
            compatible: manifest.compat(&app, provided).usable(),
            dependencies,
            unticked: BTreeSet::new(),
            app,
            manifest,
        };
        if let Some(saved) = saved.filter(|s| s.consent.is_some()) {
            let (_, optional) = setup.manifest.permissions_for(&setup.app, |_| true);
            setup.unticked = optional.into_iter().filter(|p| !saved.grants.iter().any(|g| g.covers(p))).collect();
        }
        setup.recompute();
        setup
    }

    fn recompute(&mut self) {
        let (required, optional) = self.manifest.permissions_for(&self.app, |c| self.contributions.iter().any(|x| x.id == c && x.on));
        let all: Vec<Permission> = required.iter().chain(&optional).cloned().collect();
        self.warnings = warnings(&all);
        self.permissions = required
            .into_iter()
            .map(|p| (p, true))
            .chain(optional.into_iter().map(|p| (p, false)))
            .map(|(p, required)| SetupPermission {
                sentence: p.sentence(),
                why: self.manifest.why.get(&p.to_string()).cloned(),
                on: required || !self.unticked.contains(&p),
                permission: p,
                required,
            })
            .collect();
    }

    pub(crate) fn set_contribution(&mut self, id: &str, on: bool) {
        if let Some(c) = self.contributions.iter_mut().find(|c| c.id == id && c.unavailable.is_none()) {
            c.on = on;
        }
        self.recompute();
    }

    pub(crate) fn set_permission(&mut self, p: &Permission, on: bool) {
        if self.permissions.iter().any(|r| &r.permission == p && !r.required) {
            if on {
                self.unticked.remove(p);
            } else {
                self.unticked.insert(p.clone());
            }
            self.recompute();
        }
    }

    pub(crate) fn set_full_access(&mut self, on: bool) {
        self.full_access = on && self.native.is_some();
    }

    pub fn blocker(&self) -> Option<Word> {
        if !self.compatible {
            Some(Word::SetupIncompatible)
        } else if !self.platform_ok {
            Some(Word::SetupNoHelper)
        } else if !self.contributions.iter().any(|c| c.on) {
            Some(Word::SetupChooseContribution)
        } else if self.native.is_some() && !self.full_access {
            Some(Word::SetupConsentNative)
        } else {
            None
        }
    }

    pub fn ready(&self) -> bool {
        self.blocker().is_none()
    }

    pub(crate) fn choice(&self) -> SetupChoice {
        SetupChoice {
            id: self.id.clone(),
            app: self.app.clone(),
            approval: Approval {
                version: self.version,
                contributions: self.contributions.iter().filter(|c| c.on).map(|c| c.id.clone()).collect(),
                grants: self.permissions.iter().filter(|p| p.on).map(|p| p.permission.clone()).collect(),
                full_access: self.full_access,
            },
        }
    }
}
