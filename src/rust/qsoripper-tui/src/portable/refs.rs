use qsoripper_core::{
    domain::activity::{valid_pota, valid_sota},
    proto::qsoripper::domain::{ActivityProgram, QsoRecord},
};

use crate::form::LogForm;

#[derive(Default)]
pub(super) struct Sites {
    parks: Vec<String>,
    summit: Option<String>,
}

impl Sites {
    pub(super) fn parse(text: &str) -> Result<Self, &'static str> {
        let mut sites = Self::default();
        if text.trim().is_empty() {
            return Ok(sites);
        }
        for part in text.split(',') {
            if part.trim().is_empty() {
                return Err("Enter a reference on each side of the comma.");
            }
            for item in part.trim().split(' ').filter(|s| !s.is_empty()) {
                let code = item.to_ascii_uppercase();
                if valid_pota(&code) {
                    if !sites.parks.contains(&code) {
                        sites.parks.push(code);
                    }
                } else if valid_sota(&code) {
                    if sites.summit.replace(code).is_some() {
                        return Err("Enter only one summit.");
                    }
                } else {
                    return Err("Use US-0001 or W7O/CC-001. Separate sites with commas.");
                }
            }
        }
        Ok(sites)
    }

    pub(super) fn primary(&self) -> Option<(ActivityProgram, &str)> {
        self.parks.first().map_or_else(
            || self.summit.as_deref().map(|s| (ActivityProgram::Sota, s)),
            |park| Some((ActivityProgram::Pota, park.as_str())),
        )
    }

    pub(super) fn for_visit(self, program: ActivityProgram) -> Result<Vec<String>, &'static str> {
        if program == ActivityProgram::Pota {
            if self.parks.is_empty() || self.parks.len() > 32 {
                return Err("Enter 1 to 32 parks. Put the operating site first.");
            }
            Ok(self.parks.into_iter().chain(self.summit).collect())
        } else {
            self.summit
                .filter(|_| self.parks.len() <= 32)
                .map(|s| std::iter::once(s).chain(self.parks).collect())
                .ok_or("For SOTA, enter one summit and up to 32 parks.")
        }
    }

    pub(super) fn select_summit(text: &str, site: &str) -> String {
        let parks = Self::parse(text).unwrap_or_default().parks;
        std::iter::once(site)
            .chain(parks.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(",")
    }

    pub(super) fn append(text: &str, site: &str) -> Result<String, &'static str> {
        let mut sites = Self::parse(text)?;
        if valid_pota(site) {
            if !sites.parks.iter().any(|s| s == site) {
                sites.parks.push(site.into());
            }
        } else if valid_sota(site) && sites.summit.is_none() {
            sites.summit = Some(site.into());
        } else {
            return Err("Enter only one summit.");
        }
        Ok(format_sites(&sites.parks, sites.summit.as_deref()))
    }
}

fn format_sites(parks: &[String], summit: Option<&str>) -> String {
    parks
        .iter()
        .map(String::as_str)
        .chain(summit)
        .collect::<Vec<_>>()
        .join(",")
}

pub(crate) fn worked(qso: &QsoRecord) -> String {
    format_sites(&qso.pota_refs, qso.sota_ref.as_deref())
}

pub(crate) fn local(qso: &QsoRecord) -> String {
    format_sites(&qso.my_pota_refs, qso.my_sota_ref.as_deref())
}

pub(crate) fn apply_sites(qso: &mut QsoRecord, form: &LogForm) -> anyhow::Result<()> {
    let worked =
        Sites::parse(&form.worked_sites).map_err(|e| anyhow::anyhow!("Worked sites: {e}"))?;
    let local = Sites::parse(&form.local_sites).map_err(|e| anyhow::anyhow!("Local sites: {e}"))?;
    qso.pota_refs = worked.parks;
    qso.sota_ref = worked.summit;
    qso.my_pota_refs = local.parks;
    qso.my_sota_ref = local.summit;
    Ok(())
}
