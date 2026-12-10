use prost::Message;
use serde::{Serialize, Serializer};

#[derive(Clone, PartialEq, Message)]
pub(crate) struct PetInfoSync {
    #[prost(message, optional, tag = "1")]
    pub bag: Option<PetBagInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct PetBagInfo {
    #[prost(message, repeated, tag = "1")]
    pub pets: Vec<PetBaseInfo>,
    #[prost(uint64, repeated, tag = "2")]
    pub deleted_guids: Vec<u64>,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct HomeSync {
    #[prost(message, optional, tag = "11")]
    pub home_hub: Option<HomeHub>,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct HomeHub {
    #[prost(uint64, repeated, tag = "2")]
    pub station_pets: Vec<u64>,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct PlayerData {
    #[prost(message, optional, tag = "1")]
    pub player: Option<PlayerBags>,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct PlayerBags {
    #[prost(message, optional, tag = "5")]
    pub items: Option<ItemBag>,
    #[prost(message, optional, tag = "6")]
    pub currencies: Option<CurrencyBag>,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct ItemBag {
    #[prost(message, repeated, tag = "1")]
    pub stacks: Vec<ItemStack>,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct ItemStack {
    #[prost(uint32, tag = "1")]
    pub config_id: u32,
    #[prost(int64, tag = "2")]
    pub count: i64,
    #[prost(uint64, tag = "7")]
    pub uid: u64,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct CurrencyBag {
    #[prost(message, repeated, tag = "1")]
    pub currencies: Vec<CurrencyInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub(crate) struct CurrencyInfo {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(int64, tag = "2")]
    pub count: i64,
}

#[derive(Clone, PartialEq, Message, Serialize)]
pub struct PetBaseInfo {
    #[prost(bytes = "vec", tag = "1")]
    #[serde(serialize_with = "serialize_name")]
    pub pet_name: Vec<u8>,
    #[prost(uint64, tag = "2")]
    #[serde(skip)]
    pub(crate) guid: u64,
    #[prost(uint32, tag = "3")]
    pub feature: u32,
    #[prost(message, repeated, tag = "4")]
    pub comprehension: Vec<Comprehension>,
    #[prost(message, repeated, tag = "5")]
    pub inherent_skills: Vec<PetSkillInfo>,
    #[prost(uint32, tag = "6")]
    pub lv: u32,
    #[prost(uint32, tag = "7")]
    pub config_id: u32,
    #[prost(uint32, tag = "8")]
    pub exp: u32,
    #[prost(uint32, tag = "9")]
    pub rank: u32,
    #[prost(uint64, tag = "11")]
    #[serde(skip_serializing_if = "is_default")]
    pub hero_id: u64,
    #[prost(uint32, tag = "12")]
    #[serde(skip_serializing_if = "is_default")]
    pub vitality: u32,
    #[prost(uint32, tag = "13")]
    #[serde(skip_serializing_if = "is_default")]
    pub vitality_time: u32,
    #[prost(uint32, tag = "14")]
    #[serde(skip_serializing_if = "is_default")]
    pub genetic_recombination_times: u32,
    #[prost(bool, tag = "15")]
    pub is_lock: bool,
    #[prost(uint32, tag = "16")]
    #[serde(skip_serializing_if = "is_default")]
    pub gene_state: u32,
    #[prost(message, repeated, tag = "17")]
    pub gene_infos: Vec<NewGeneInfo>,
    #[prost(uint32, tag = "18")]
    #[serde(skip_serializing_if = "is_default")]
    pub ur_pos: u32,
    #[prost(uint32, tag = "19")]
    #[serde(skip_serializing_if = "is_default")]
    pub speed: u32,
    #[prost(uint32, tag = "20")]
    #[serde(skip_serializing_if = "is_default")]
    pub work_build: u32,
    #[prost(uint32, tag = "21")]
    pub work_status: u32,
    #[prost(uint32, repeated, tag = "22")]
    pub talent_id: Vec<u32>,
    #[prost(uint32, tag = "23")]
    #[serde(skip_serializing_if = "is_default")]
    pub capacity_id: u32,
    #[prost(uint32, tag = "24")]
    #[serde(skip_serializing_if = "is_default")]
    pub roulette_pos: u32,
    #[prost(uint32, tag = "25")]
    pub satiety_val: u32,
    #[prost(uint32, tag = "26")]
    #[serde(skip_serializing_if = "is_default")]
    pub canteen_id: u32,
    #[prost(uint32, tag = "27")]
    #[serde(skip_serializing_if = "is_default")]
    pub work_start_time: u32,
    #[prost(bool, tag = "28")]
    #[serde(skip_serializing_if = "is_default")]
    pub work_pause: bool,
    #[prost(uint32, tag = "29")]
    pub box_id: u32,
    #[prost(uint32, tag = "30")]
    pub grade: u32,
    #[prost(uint32, tag = "32")]
    #[serde(skip_serializing_if = "is_default")]
    pub special: u32,
    #[prost(uint32, tag = "33")]
    pub base_lv: u32,
    #[prost(uint32, tag = "34")]
    pub catch_item: u32,
    #[prost(uint32, tag = "35")]
    pub auto_state: u32,
    #[prost(uint32, tag = "36")]
    #[serde(skip_serializing_if = "is_default")]
    pub station_time: u32,
    #[prost(uint32, tag = "37")]
    #[serde(skip_serializing_if = "is_default")]
    pub favor_val: u32,
    #[prost(uint32, tag = "38")]
    pub favor_lv: u32,
    #[prost(uint32, tag = "39")]
    #[serde(skip_serializing_if = "is_default")]
    pub daily_favor_time: u32,
    #[prost(message, optional, tag = "40")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daily_favor_val: Option<DailyFavorInfo>,
    #[prost(uint32, tag = "41")]
    pub r#type: u32,
    #[prost(uint32, tag = "42")]
    pub color: u32,
    #[prost(message, repeated, tag = "43")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labor_infos: Vec<LaborInfo>,
    #[prost(message, optional, tag = "44")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mutation_info: Option<MutationGeneInfo>,
    #[prost(bool, tag = "45")]
    pub station_lock: bool,
    #[prost(uint32, tag = "46")]
    #[serde(skip_serializing_if = "is_default")]
    pub customized_id: u32,
    #[prost(uint32, tag = "47")]
    #[serde(skip_serializing_if = "is_default")]
    pub daily_favor_count: u32,
    #[prost(uint32, tag = "48")]
    pub suppress_lv: u32,
    #[prost(uint32, tag = "49")]
    pub original_type: u32,
    #[prost(uint32, tag = "50")]
    #[serde(skip_serializing_if = "is_default")]
    pub tour_state: u32,
    #[prost(uint32, tag = "51")]
    pub colorful: u32,
    #[prost(uint32, tag = "52")]
    #[serde(skip_serializing_if = "is_default")]
    pub wear_skin_id: u32,
    #[prost(bool, tag = "53")]
    #[serde(skip_serializing_if = "is_default")]
    pub work_hungry: bool,
    #[prost(uint32, tag = "54")]
    #[serde(skip_serializing_if = "is_default")]
    pub mutation_times: u32,
    #[prost(bool, tag = "55")]
    #[serde(skip_serializing_if = "is_default")]
    pub can_not_release: bool,
    #[prost(uint64, tag = "56")]
    pub soul_link_level: u64,
    #[prost(bool, tag = "57")]
    #[serde(skip_serializing_if = "is_default")]
    pub is_initial_partner: bool,
    #[prost(uint32, tag = "58")]
    pub talent_grade: u32,
    #[prost(uint32, tag = "59")]
    #[serde(skip_serializing_if = "is_default")]
    pub show_build_guid: u32,
    #[prost(uint32, tag = "60")]
    #[serde(skip_serializing_if = "is_default")]
    pub ops_id: u32,
    #[prost(message, repeated, tag = "61")]
    pub kibo_comprehension: Vec<Comprehension>,
}

#[derive(Clone, PartialEq, Message, Serialize)]
pub struct LaborInfo {
    #[prost(uint32, tag = "1")]
    pub labor_id: u32,
    #[prost(uint32, tag = "2")]
    pub labor_grade: u32,
    #[prost(uint32, tag = "3")]
    pub upper_labor_grade: u32,
    #[prost(uint32, tag = "4")]
    pub labor_exp: u32,
}

#[derive(Clone, PartialEq, Message, Serialize)]
pub struct DailyFavorInfo {
    #[prost(uint32, tag = "1")]
    pub source_type: u32,
    #[prost(uint32, tag = "2")]
    pub favor_val: u32,
}

#[derive(Clone, PartialEq, Message, Serialize)]
pub struct MutationGeneInfo {
    #[prost(uint32, tag = "1")]
    pub pos: u32,
    #[prost(uint32, tag = "2")]
    pub gene_id: u32,
}

#[derive(Clone, PartialEq, Message, Serialize)]
pub struct Comprehension {
    #[prost(uint32, tag = "1")]
    pub attr_id: u32,
    #[prost(int32, tag = "2")]
    pub value: i32,
    #[prost(uint32, tag = "3")]
    pub level: u32,
    #[prost(uint32, tag = "4")]
    pub cur_exp: u32,
    #[prost(uint32, tag = "5")]
    pub init_level: u32,
    #[prost(bool, tag = "6")]
    pub feed_fruit: bool,
}

#[derive(Clone, PartialEq, Message, Serialize)]
pub struct PetSkillInfo {
    #[prost(uint32, tag = "1")]
    pub skill_id: u32,
    #[prost(uint32, tag = "2")]
    pub skill_lv: u32,
    #[prost(uint32, tag = "3")]
    pub skill_slot: u32,
    #[prost(uint32, tag = "4")]
    pub r#type: u32,
}

#[derive(Clone, PartialEq, Message, Serialize)]
pub struct NewGeneInfo {
    #[prost(uint32, tag = "1")]
    pub pos: u32,
    #[prost(uint32, tag = "2")]
    pub gene_id: u32,
    #[prost(uint32, tag = "3")]
    pub gene_lv: u32,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn serialize_name<S: Serializer>(name: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    match std::str::from_utf8(name) {
        Ok(name) => serializer.serialize_str(name),
        Err(_) => name.serialize(serializer),
    }
}
