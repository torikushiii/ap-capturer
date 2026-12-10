use serde::Serialize;

use crate::proto::Comprehension;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Aptitude {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hp: Option<StatAptitude>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attack: Option<StatAptitude>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub def: Option<StatAptitude>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crit_rate: Option<StatAptitude>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub break_value: Option<StatAptitude>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ex_power: Option<StatAptitude>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StatAptitude {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade: Option<&'static str>,
    pub level: u32,
    pub value: i32,
}

fn letter(level: u32) -> Option<&'static str> {
    Some(match level {
        1 => "F",
        2 => "E",
        3 => "D",
        4 => "C",
        5 => "B",
        6 => "A",
        7 => "S",
        8 => "SS",
        9 => "SSS",
        _ => return None,
    })
}

pub(crate) fn from_comprehension(entries: &[Comprehension]) -> Option<Aptitude> {
    let mut aptitude = Aptitude::default();
    let mut any = false;
    for entry in entries {
        let slot = match entry.attr_id {
            5 => &mut aptitude.hp,
            1 => &mut aptitude.attack,
            3 => &mut aptitude.def,
            7 => &mut aptitude.crit_rate,
            230 => &mut aptitude.break_value,
            229 => &mut aptitude.ex_power,
            _ => continue,
        };
        if slot.is_none() {
            *slot = Some(StatAptitude {
                grade: letter(entry.level),
                level: entry.level,
                value: entry.value,
            });
            any = true;
        }
    }
    any.then_some(aptitude)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(attr_id: u32, level: u32, value: i32) -> Comprehension {
        Comprehension {
            attr_id,
            value,
            level,
            ..Default::default()
        }
    }

    /// Clodime 9496 as captured; its radar reads S HP, C ATK, D DEF, C CRIT,
    /// A Break, D EX.
    #[test]
    fn maps_comprehension_to_radar_letters() {
        let aptitude = from_comprehension(&[
            entry(1, 4, 110),
            entry(3, 3, 100),
            entry(5, 7, 140),
            entry(7, 4, 200),
            entry(229, 3, 100),
            entry(230, 6, 130),
        ])
        .expect("aptitude");
        let grade = |stat: &Option<StatAptitude>| stat.as_ref().and_then(|s| s.grade);
        assert_eq!(grade(&aptitude.hp), Some("S"));
        assert_eq!(grade(&aptitude.attack), Some("C"));
        assert_eq!(grade(&aptitude.def), Some("D"));
        assert_eq!(grade(&aptitude.crit_rate), Some("C"));
        assert_eq!(grade(&aptitude.break_value), Some("A"));
        assert_eq!(grade(&aptitude.ex_power), Some("D"));
    }

    /// Icel 6278 (SS ATK, E HP/CRIT), Maewolf 7112 (SSS EX) and Autamit 6251
    /// (F Break) cover the ends of the scale.
    #[test]
    fn maps_the_ends_of_the_scale() {
        let grade = |level| {
            from_comprehension(&[entry(5, level, 0)])
                .and_then(|a| a.hp)
                .and_then(|hp| hp.grade)
        };
        assert_eq!(grade(1), Some("F"));
        assert_eq!(grade(2), Some("E"));
        assert_eq!(grade(8), Some("SS"));
        assert_eq!(grade(9), Some("SSS"));
    }

    #[test]
    fn unknown_levels_keep_the_level_without_a_letter() {
        let aptitude = from_comprehension(&[entry(5, 10, 150)]).expect("aptitude");
        let hp = aptitude.hp.expect("hp");
        assert_eq!((hp.grade, hp.level), (None, 10));
        assert!(from_comprehension(&[]).is_none());
    }
}
