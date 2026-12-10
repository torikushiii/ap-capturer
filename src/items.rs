use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Number;

use crate::{
    CoverageStatus,
    proto::{CurrencyBag, ItemBag, PlayerBags},
};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ItemCount {
    pub config_id: u32,
    pub count: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CurrencyCount {
    pub id: u32,
    pub count: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemsCoverage {
    pub status: CoverageStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<Number>,
    pub complete: bool,
}

#[derive(Default)]
pub(crate) struct Inventory {
    stacks: BTreeMap<(u64, u32), i64>,
    currencies: BTreeMap<u32, i64>,
    seen: bool,
    snapshot: bool,
    observed_at: Option<Number>,
}

impl Inventory {
    pub(crate) fn apply(&mut self, bags: PlayerBags, snapshot: bool, timestamp: Option<Number>) {
        if snapshot {
            self.stacks.clear();
            self.currencies.clear();
            self.snapshot = true;
        }
        if let Some(ItemBag { stacks }) = bags.items {
            for stack in stacks.into_iter().filter(|stack| stack.config_id != 0) {
                let key = (stack.uid, stack.config_id);
                if stack.count > 0 {
                    self.stacks.insert(key, stack.count);
                } else {
                    self.stacks.remove(&key);
                }
            }
        }
        if let Some(CurrencyBag { currencies }) = bags.currencies {
            for currency in currencies.into_iter().filter(|c| c.id != 0) {
                self.currencies.insert(currency.id, currency.count);
            }
        }
        self.seen = true;
        if timestamp.is_some() {
            self.observed_at = timestamp;
        }
    }

    pub(crate) fn items(&self) -> Option<Vec<ItemCount>> {
        self.seen.then(|| {
            let mut totals = BTreeMap::<u32, i64>::new();
            for (&(_, config_id), &count) in &self.stacks {
                *totals.entry(config_id).or_default() += count;
            }
            totals
                .into_iter()
                .map(|(config_id, count)| ItemCount { config_id, count })
                .collect()
        })
    }

    pub(crate) fn currencies(&self) -> Option<Vec<CurrencyCount>> {
        self.seen.then(|| {
            self.currencies
                .iter()
                .map(|(&id, &count)| CurrencyCount { id, count })
                .collect()
        })
    }

    pub(crate) fn coverage(&self) -> ItemsCoverage {
        ItemsCoverage {
            status: if self.seen {
                CoverageStatus::Observed
            } else {
                CoverageStatus::Unobserved
            },
            observed_at: self.observed_at.clone(),
            complete: self.snapshot,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{CurrencyInfo, ItemStack};

    fn bags(stacks: &[(u32, i64, u64)], currencies: &[(u32, i64)]) -> PlayerBags {
        PlayerBags {
            items: Some(ItemBag {
                stacks: stacks
                    .iter()
                    .map(|&(config_id, count, uid)| ItemStack {
                        config_id,
                        count,
                        uid,
                    })
                    .collect(),
            }),
            currencies: Some(CurrencyBag {
                currencies: currencies
                    .iter()
                    .map(|&(id, count)| CurrencyInfo { id, count })
                    .collect(),
            }),
        }
    }

    fn counts(inventory: &Inventory) -> Vec<(u32, i64)> {
        inventory
            .items()
            .unwrap_or_default()
            .into_iter()
            .map(|item| (item.config_id, item.count))
            .collect()
    }

    #[test]
    fn snapshot_sums_stacks_and_marks_the_bag_complete() {
        let mut inventory = Inventory::default();
        assert!(inventory.items().is_none());
        assert!(!inventory.coverage().complete);

        inventory.apply(
            bags(
                &[(1760000, 1000, 1), (1760000, 180, 2), (402000, 1264, 3)],
                &[(103, 50)],
            ),
            true,
            None,
        );
        assert_eq!(counts(&inventory), [(402000, 1264), (1760000, 1180)]);
        assert_eq!(
            inventory.currencies().unwrap(),
            [CurrencyCount { id: 103, count: 50 }]
        );
        let coverage = inventory.coverage();
        assert_eq!(coverage.status, CoverageStatus::Observed);
        assert!(coverage.complete);
    }

    #[test]
    fn updates_replace_stacks_by_uid_and_drop_empty_ones() {
        let mut inventory = Inventory::default();
        inventory.apply(
            bags(&[(1760000, 1180, 1), (402000, 5, 2)], &[(103, 50)]),
            true,
            None,
        );
        let update = PlayerBags {
            items: bags(&[(1760000, 1100, 1), (402000, 0, 2), (402003, 18, 9)], &[]).items,
            currencies: bags(&[], &[(103, 40)]).currencies,
        };
        inventory.apply(update, false, None);
        assert_eq!(counts(&inventory), [(402003, 18), (1760000, 1100)]);
        assert_eq!(inventory.currencies().unwrap()[0].count, 40);
        assert!(inventory.coverage().complete);
    }

    #[test]
    fn updates_without_a_snapshot_are_partial() {
        let mut inventory = Inventory::default();
        inventory.apply(bags(&[(402000, 3, 1)], &[]), false, None);
        assert_eq!(counts(&inventory), [(402000, 3)]);
        assert!(!inventory.coverage().complete);
    }
}
