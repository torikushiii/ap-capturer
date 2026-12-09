use std::{collections::BTreeMap, sync::OnceLock};

use serde::{Deserialize, Serialize};

const KIBO_REFERENCE: &str = include_str!("data/kibo_reference.json");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Species {
    pub name_jp: String,
    pub farm_size: Option<u32>,
    pub farm_recommended: bool,
    pub work_score_ranges: Vec<WorkScoreRange>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkScoreRange {
    pub work_type: u32,
    pub min: u32,
    pub max: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reference {
    #[allow(dead_code)]
    build: String,
    #[allow(dead_code)]
    source: String,
    #[allow(dead_code)]
    work_scores_confirmed: bool,
    kibo: BTreeMap<u32, Species>,
}

static REFERENCE: OnceLock<Reference> = OnceLock::new();

fn load() -> &'static Reference {
    REFERENCE.get_or_init(|| {
        serde_json::from_str(KIBO_REFERENCE).expect("embedded Kibo reference is valid")
    })
}

pub(crate) fn species(config_id: u32) -> Option<Species> {
    load().kibo.get(&config_id).cloned()
}
