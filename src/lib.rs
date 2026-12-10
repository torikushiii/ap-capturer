mod aptitude;
mod frames;
mod items;
pub mod listener;
mod proto;
mod reference;

use std::{collections::BTreeMap, io::Write, path::Path};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Number;

pub use aptitude::{Aptitude, StatAptitude};
pub use frames::{follow_file, replay_file};
pub use items::{CurrencyCount, ItemCount, ItemsCoverage};
pub use proto::{
    Comprehension, DailyFavorInfo, LaborInfo, MutationGeneInfo, NewGeneInfo, PetBaseInfo,
    PetSkillInfo,
};
pub use reference::{Species, WorkScoreRange};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Export {
    pub promilia: Promilia,
}

impl Default for Export {
    fn default() -> Self {
        Bag::default().snapshot()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Promilia {
    pub pet_individuals: Vec<Individual>,
    pub species_counts: BTreeMap<u32, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<ItemCount>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currencies: Option<Vec<CurrencyCount>>,
    pub coverage: Coverage,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Individual {
    pub guid: String,
    #[serde(flatten)]
    pub pet: PetBaseInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub species: Option<Species>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aptitude: Option<Aptitude>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<Number>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub pet_individuals: PetCoverage,
    pub inventory_containers: ContainerCoverage,
    pub items: ItemsCoverage,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PetCoverage {
    pub status: CoverageStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_observed_at: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<&'static str>,
    pub complete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_pets: Option<WorkingCoverage>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkingCoverage {
    pub expected: usize,
    pub received: usize,
    pub pending_guids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CoverageStatus {
    Unobserved,
    Observed,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerCoverage {
    pub pet_individuals: BagCoverage,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BagCoverage {
    pub status: CoverageStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_snapshot_observed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<&'static str>,
    pub complete: bool,
    pub observed_record_count: usize,
}

#[derive(Default)]
pub(crate) struct Bag {
    pets: BTreeMap<String, Individual>,
    seen: bool,
    first_observed_at: Option<Number>,
    observed_at: Option<Number>,
    working: Option<std::collections::BTreeSet<String>>,
    inventory: items::Inventory,
}

impl Bag {
    pub(crate) fn apply_items(
        &mut self,
        bags: proto::PlayerBags,
        snapshot: bool,
        timestamp: Option<Number>,
    ) {
        self.inventory.apply(bags, snapshot, timestamp);
    }

    pub(crate) fn set_working(&mut self, guids: Vec<u64>) {
        self.working = Some(
            guids
                .into_iter()
                .filter(|guid| *guid != 0)
                .map(|guid| guid.to_string())
                .collect(),
        );
    }

    fn working_coverage(&self) -> Option<WorkingCoverage> {
        let working = self.working.as_ref()?;
        let pending_guids: Vec<String> = working
            .iter()
            .filter(|guid| !self.pets.contains_key(*guid))
            .cloned()
            .collect();
        Some(WorkingCoverage {
            expected: working.len(),
            received: working.len() - pending_guids.len(),
            pending_guids,
        })
    }

    pub(crate) fn apply(&mut self, update: proto::PetBagInfo, timestamp: Option<Number>) {
        for pet in update.pets.into_iter().filter(|pet| pet.guid != 0) {
            let guid = pet.guid.to_string();
            let species = reference::species(pet.config_id);
            let aptitude = aptitude::from_comprehension(&pet.comprehension);
            self.pets.insert(
                guid.clone(),
                Individual {
                    guid,
                    pet,
                    species,
                    aptitude,
                    observed_at: timestamp.clone(),
                },
            );
        }
        for guid in update.deleted_guids {
            let guid = guid.to_string();
            self.pets.remove(&guid);
            if let Some(working) = self.working.as_mut() {
                working.remove(&guid);
            }
        }

        self.seen = true;
        if let Some(timestamp) = timestamp {
            self.first_observed_at
                .get_or_insert_with(|| timestamp.clone());
            self.observed_at = Some(timestamp);
        }
    }

    pub(crate) fn snapshot(&self) -> Export {
        let mut species_counts = BTreeMap::new();
        let pet_individuals = self
            .pets
            .values()
            .map(|row| {
                *species_counts.entry(row.pet.config_id).or_default() += 1;
                row.clone()
            })
            .collect();
        let status = if self.seen {
            CoverageStatus::Observed
        } else {
            CoverageStatus::Unobserved
        };
        Export {
            promilia: Promilia {
                pet_individuals,
                species_counts,
                items: self.inventory.items(),
                currencies: self.inventory.currencies(),
                coverage: Coverage {
                    items: self.inventory.coverage(),
                    pet_individuals: PetCoverage {
                        status,
                        first_observed_at: self.first_observed_at.clone(),
                        observed_at: self.observed_at.clone(),
                        scope: self.seen.then_some("observed-individuals"),
                        complete: false,
                        working_pets: self.working_coverage(),
                    },
                    inventory_containers: ContainerCoverage {
                        pet_individuals: BagCoverage {
                            status,
                            observed_at: self.observed_at.clone(),
                            initial_snapshot_observed: self.seen.then_some(false),
                            scope: self.seen.then_some("observed-container-only"),
                            complete: false,
                            observed_record_count: self.pets.len(),
                        },
                    },
                },
            },
        }
    }
}

impl Export {
    pub fn summary(&self) -> String {
        let promilia = &self.promilia;
        let count = promilia.pet_individuals.len();
        let kibos = if count == 1 { "Kibo" } else { "Kibos" };
        match &promilia.coverage.pet_individuals.working_pets {
            None => format!("{count} {kibos} received."),
            Some(working) if working.pending_guids.is_empty() => format!(
                "{count} {kibos} received, including all {} working at buildings.",
                working.expected
            ),
            Some(working) => format!(
                "{count} {kibos} received. Waiting for {} of {} Kibos working at buildings; \
                 the game sends them as they update, which can take a few minutes.",
                working.pending_guids.len(),
                working.expected
            ),
        }
    }
}

pub fn write_json(mut writer: impl Write, export: &Export, pretty: bool) -> Result<()> {
    if pretty {
        serde_json::to_writer_pretty(&mut writer, export)?;
    } else {
        serde_json::to_writer(&mut writer, export)?;
    }
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

pub fn save_json(export: &Export, destination: &Path, source: Option<&Path>) -> Result<()> {
    let is_source = match source {
        Some(source) => {
            destination == source
                || (destination.try_exists()?
                    && source.try_exists()?
                    && same_file::is_same_file(destination, source)?)
        }
        None => false,
    };
    ensure!(
        !is_source,
        "choose a different path from the input frame file"
    );

    let directory = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(directory)
        .with_context(|| format!("creating export in {}", directory.display()))?;
    write_json(temp.as_file_mut(), export, true)?;
    temp.persist(destination)
        .with_context(|| format!("saving {}", destination.display()))?;
    Ok(())
}
